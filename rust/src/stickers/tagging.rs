use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use tokio::sync::mpsc;
use tokio::time::{sleep_until, Instant};

use crate::api::chat_completion;
use crate::api::provider_config::{
    all_character_cards_snapshot, load_persona_library, CharacterCardDto,
};
use crate::api::stickers::{StickerLibraryScope, StickerMediaDto};
use crate::living_timeline::{read_live, resolve_local_clock, Availability};
use crate::memory::{now_ms, DbResult, Store};

use super::{add, known_labels, media, selection, tag_ai, tag_user, Labels, LIMIT};

enum Job {
    ScanLibrary,
    User {
        card: Box<CharacterCardDto>,
        media: StickerMediaDto,
        allow_steal: bool,
    },
    Group {
        store: Store,
        group: String,
        message: String,
    },
}

type LabelResult = Result<Option<Labels>, (u16, String)>;

fn enqueue(job: Job) {
    static QUEUE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let sender = QUEUE.get_or_init(|| {
        let (sender, receiver) = mpsc::channel(2 * LIMIT);
        tokio::spawn(run(receiver));
        sender
    });
    // Optional work. Keep the queue bounded even during large import bursts.
    let _ = sender.try_send(job);
}

pub(crate) fn schedule_library() {
    enqueue(Job::ScanLibrary);
}

pub(crate) fn schedule_user(card: CharacterCardDto, media: StickerMediaDto, allow_steal: bool) {
    enqueue(Job::User {
        card: Box::new(card),
        media,
        allow_steal,
    });
}

pub(crate) fn schedule_group(store: Store, group: String, message: String) {
    enqueue(Job::Group {
        store,
        group,
        message,
    });
}

struct Rate {
    next: Instant,
    attempts: HashMap<(bool, String), Instant>,
}

impl Rate {
    async fn tag<P, Label, Response>(
        &mut self,
        path: &str,
        ai: bool,
        id: &str,
        providers: impl IntoIterator<Item = P>,
        label: Label,
    ) -> Option<Labels>
    where
        Label: FnMut(P, String) -> Response,
        Response: Future<Output = LabelResult>,
    {
        let key = (ai, id.to_owned());
        let now = Instant::now();
        self.attempts.retain(|_, expires| *expires > now);
        if self.attempts.contains_key(&key) {
            return None;
        }
        let mut providers = providers.into_iter().peekable();
        providers.peek()?;
        let path = path.to_owned();
        let encoded = tokio::task::spawn_blocking(move || {
            let frame = media::first_frame(&path).ok()?;
            crate::api::image_generation::encode_downloaded_image(frame.as_slice(), frame.len())
                .ok()
                .map(|v| v.1)
        })
        .await
        .ok()
        .flatten()?;
        let result = self.try_providers(&encoded, providers, label).await;
        if result.is_none() {
            eprintln!("[stickers] tagging failed for key={key:?}; backing off 30m");
            self.attempts
                .insert(key, Instant::now() + Duration::from_secs(30 * 60));
        }
        result
    }

    async fn try_providers<P, Label, Response>(
        &mut self,
        encoded: &str,
        providers: impl IntoIterator<Item = P>,
        mut label: Label,
    ) -> Option<Labels>
    where
        Label: FnMut(P, String) -> Response,
        Response: Future<Output = LabelResult>,
    {
        for provider in providers {
            sleep_until(self.next).await;
            let result = label(provider, encoded.to_owned()).await;
            self.next = Instant::now()
                + Duration::from_secs(if matches!(result, Err((429, _))) {
                    45
                } else {
                    4
                });
            if let Ok(Some(labels)) = result {
                return Some(labels);
            }
        }
        None
    }
}

fn vision(
    cards: impl Iterator<Item = String>,
) -> impl Iterator<Item = chat_completion::StickerVisionProvider> {
    cards.filter_map(|id| chat_completion::sticker_vision_provider(&id))
}

async fn label_vision(
    provider: chat_completion::StickerVisionProvider,
    frame: String,
) -> LabelResult {
    provider.label(frame).await
}

async fn run(mut receiver: mpsc::Receiver<Job>) {
    let mut library = VecDeque::new();
    let mut rate = Rate {
        next: Instant::now(),
        attempts: HashMap::new(),
    };
    loop {
        let job = if library.is_empty() {
            receiver.recv().await
        } else {
            receiver.try_recv().ok()
        };
        match job {
            Some(Job::ScanLibrary) => {
                // SQLite (including its busy wait) never runs on the chat runtime's workers.
                if let Ok(Ok(items)) = tokio::task::spawn_blocking(pending_library).await {
                    library = VecDeque::from(items);
                }
            }
            Some(Job::User {
                card,
                media,
                allow_steal,
            }) => {
                process_user(&mut rate, *card, media, allow_steal).await;
            }
            Some(Job::Group {
                store,
                group,
                message,
            }) => {
                process_group(&mut rate, store, group, message).await;
            }
            None => {
                let Some((id, hash, thumb)) = library.pop_front() else {
                    break;
                };
                process_library(&mut rate, id, hash, thumb).await;
            }
        }
    }
}

fn pending_library() -> DbResult<Vec<(String, String, String)>> {
    Store::current()?.read_with(|conn| {
        let mut pending = conn.prepare_cached(
            "SELECT sticker_id,sha256,thumb_path FROM stickers
             WHERE library_scope='ai' AND tagged_at_ms IS NULL ORDER BY created_at_ms DESC,sort_order",
        )?;
        let rows = pending.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    })
}

async fn process_library(rate: &mut Rate, id: String, hash: String, path: String) {
    let hash_for_query = hash.clone();
    let labels = tokio::task::spawn_blocking(move || {
        Store::current()?.read_with(|conn| known_labels(conn, &hash_for_query))
    })
    .await;
    let Ok(Ok(labels)) = labels else { return };
    let labels = if let Some(labels) = labels {
        labels
    } else {
        let library = load_persona_library();
        let active = library.active_card_id;
        let others = library
            .cards
            .into_iter()
            .map(|card| card.id)
            .filter(|id| id != &active);
        let providers = vision(std::iter::once(active.clone()).chain(others));
        let Some(labels) = rate.tag(&path, true, &id, providers, label_vision).await else {
            return;
        };
        labels
    };
    let _ = tokio::task::spawn_blocking(move || {
        Store::current()?.write_with(|tx| tag_ai(tx, &id, &labels))
    })
    .await;
}

async fn process_user(
    rate: &mut Rate,
    card: CharacterCardDto,
    sticker: StickerMediaDto,
    allow_steal: bool,
) {
    let Ok(Ok(Some((sticker, labels)))) = tokio::task::spawn_blocking(move || -> DbResult<_> {
        if !media::valid_chat_media(&sticker) {
            return Ok(None);
        }
        let store = Store::current()?;
        let labels = store.read_with(|conn| known_labels(conn, &sticker.sha256))?;
        Ok(Some((sticker, labels)))
    })
    .await
    else {
        return;
    };
    let labels = if let Some(labels) = labels {
        labels
    } else {
        let Some(labels) = rate
            .tag(
                &sticker.thumb_path,
                false,
                &sticker.sha256,
                vision(std::iter::once(card.id.clone())),
                label_vision,
            )
            .await
        else {
            return;
        };
        labels
    };
    let _ = tokio::task::spawn_blocking(move || -> DbResult<()> {
        let store = Store::current()?;
        store.write_with(|tx| tag_user(tx, &sticker.sha256, &labels))?;
        if allow_steal {
            maybe_steal(&store, &card, &sticker, &labels, selection::random_unit())?;
        }
        Ok(())
    })
    .await;
}

struct GroupExposure {
    group: String,
    message: String,
    media: StickerMediaDto,
    from_card: Option<String>,
    at: i64,
    offset: i32,
    allow_steal: bool,
}

impl GroupExposure {
    fn load(conn: &Connection, group: String, message: String) -> DbResult<Option<Self>> {
        let row = conn.query_row(
            "SELECT m.sticker_media_json,m.sender_card_id,m.sent_at_ms,m.local_offset_minutes,
                    CASE WHEN m.sender_card_id IS NULL THEN m.content ELSE coalesce((
                        SELECT u.content FROM group_messages u
                        WHERE u.group_id=m.group_id AND u.turn_id=m.turn_id AND u.sender_card_id IS NULL
                        ORDER BY u.position DESC LIMIT 1
                    ),m.content) END
             FROM group_messages m
             WHERE m.group_id=?1 AND m.message_id=?2 AND m.recalled=0 AND m.sticker_media_json IS NOT NULL",
            params![group, message],
            |row| Ok((row.get::<_, String>(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get::<_, String>(4)?)),
        ).optional()?;
        row.map(|(encoded, from_card, at, offset, context)| {
            Ok(Self {
                group,
                message,
                media: serde_json::from_str(&encoded)?,
                from_card,
                at,
                offset,
                allow_steal: selection::playful_context(&context),
            })
        })
        .transpose()
    }

    fn present(&self, conn: &Connection) -> DbResult<Vec<String>> {
        let clock = resolve_local_clock(self.at, self.offset);
        let mut stmt = conn.prepare_cached(
            "SELECT card_id FROM chat_group_members WHERE group_id=?1 AND joined_at_ms<=?2",
        )?;
        let mut rows = stmt.query(params![self.group, self.at])?;
        let mut result = Vec::new();
        while let Some(row) = rows.next()? {
            let card: String = row.get(0)?;
            if Some(&card) != self.from_card.as_ref()
                && !read_live(conn, &card)?.is_some_and(|live| {
                    live.local_date == clock.local_date
                        && live.condition_at(self.at).availability == Availability::Busy
                })
            {
                result.push(card);
            }
        }
        Ok(result)
    }

    fn still_delivered(&self, conn: &Connection) -> DbResult<bool> {
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM group_messages WHERE group_id=?1 AND message_id=?2 AND recalled=0)",
            params![self.group, self.message],
            |row| row.get(0),
        )?)
    }
}

async fn process_group(rate: &mut Rate, store: Store, group: String, message: String) {
    let Ok(Ok(Some((observed, audience, known)))) = tokio::task::spawn_blocking({
        let store = store.clone();
        move || {
            store.read_with(|conn| {
                let Some(observed) = GroupExposure::load(conn, group, message)? else {
                    return Ok(None);
                };
                let present = observed.present(conn)?;
                let audience: Vec<_> = all_character_cards_snapshot()
                    .into_iter()
                    .filter(|card| present.contains(&card.id))
                    .collect();
                let known = known_labels(conn, &observed.media.sha256)?;
                Ok(Some((observed, audience, known)))
            })
        }
    })
    .await
    else {
        return;
    };
    let labels = if let Some(known) = known {
        known
    } else {
        let Some(labels) = rate
            .tag(
                &observed.media.thumb_path,
                false,
                &observed.media.sha256,
                vision(audience.iter().map(|card| card.id.clone())),
                label_vision,
            )
            .await
        else {
            return;
        };
        labels
    };
    let _ = tokio::task::spawn_blocking(move || -> DbResult<()> {
        if observed.from_card.is_none() {
            store.write_with(|tx| {
                if observed.still_delivered(tx)? {
                    tag_user(tx, &observed.media.sha256, &labels)?;
                }
                Ok(())
            })?;
        }
        share_group_sticker(
            &store,
            &observed,
            &audience,
            &labels,
            selection::random_unit,
        )
    })
    .await;
}

fn share_group_sticker(
    store: &Store,
    exposure: &GroupExposure,
    audience: &[CharacterCardDto],
    labels: &Labels,
    mut draw: impl FnMut() -> f64,
) -> DbResult<()> {
    if !exposure.allow_steal {
        return Ok(());
    }
    let mut recipients = Vec::new();
    for card in audience
        .iter()
        .filter(|card| Some(&card.id) != exposure.from_card.as_ref())
    {
        let taste = selection::taste(store, card)?;
        if !taste.avoid.contains(&labels.vibe) && draw() < taste.tendency {
            recipients.push(&card.id);
        }
    }
    if recipients.is_empty() {
        return Ok(());
    }
    let source = exposure.from_card.as_deref().unwrap_or("user");
    save_steal(
        store,
        &exposure.media,
        labels,
        exposure.from_card.is_none(),
        |tx| exposure.still_delivered(tx),
        |tx, id| {
            let present = exposure.present(tx)?;
            for card in recipients.iter().filter(|card| present.contains(card)) {
                pocket_stolen(tx, card, id, source, exposure.at)?;
            }
            Ok(())
        },
    )
}

fn pocket_stolen(conn: &Connection, card: &str, id: &str, from: &str, at: i64) -> DbResult<()> {
    conn.execute(
        "INSERT INTO role_sticker_pocket(card_id,sticker_id,affinity,stolen_from,stolen_at_ms)
         VALUES(?1,?2,0.4,?3,?4)
         ON CONFLICT(card_id,sticker_id) DO UPDATE SET stolen_from=excluded.stolen_from,
          stolen_at_ms=excluded.stolen_at_ms,affinity=max(affinity,excluded.affinity)
         WHERE stolen_at_ms IS NULL",
        params![card, id, from, at],
    )?;
    Ok(())
}

fn ai_id(conn: &Connection, sha: &str) -> DbResult<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT sticker_id FROM stickers WHERE library_scope='ai' AND sha256=?1",
            [sha],
            |row| row.get(0),
        )
        .optional()?)
}

pub(super) fn maybe_steal(
    store: &Store,
    card: &CharacterCardDto,
    sticker: &StickerMediaDto,
    labels: &Labels,
    roll: f64,
) -> DbResult<()> {
    let taste = selection::taste(store, card)?;
    if taste.avoid.contains(&labels.vibe) || roll >= taste.tendency {
        return Ok(());
    }
    let at = now_ms();
    save_steal(
        store,
        sticker,
        labels,
        true,
        |_| Ok(true),
        |tx, id| pocket_stolen(tx, &card.id, id, "user", at),
    )
}

fn save_steal(
    store: &Store,
    sticker: &StickerMediaDto,
    labels: &Labels,
    copy_if_missing: bool,
    still_relevant: impl Fn(&Connection) -> DbResult<bool>,
    pocket: impl Fn(&Connection, &str) -> DbResult<()>,
) -> DbResult<()> {
    let has_room = store.write_with(|tx| {
        if !still_relevant(tx)? {
            return Ok(false);
        }
        if let Some(id) = ai_id(tx, &sticker.sha256)? {
            tag_ai(tx, &id, labels)?;
            pocket(tx, &id)?;
            return Ok(false);
        }
        if !copy_if_missing {
            return Ok(false);
        }
        let count: i64 = tx.query_row(
            "SELECT count(*) FROM stickers WHERE library_scope='ai'",
            [],
            |row| row.get(0),
        )?;
        Ok(count < LIMIT as i64)
    })?;
    if !has_room {
        return Ok(());
    }

    let candidate = media::copy_into_ai(sticker, store.data_dir())?;
    let saved = store.write_with(|tx| {
        if !still_relevant(tx)? {
            return Ok(false);
        }
        let added = add(tx, StickerLibraryScope::Ai, vec![candidate.clone()])?;
        if let Some(id) = ai_id(tx, &sticker.sha256)? {
            tag_ai(tx, &id, labels)?;
            pocket(tx, &id)?;
        }
        Ok(!added.added_ids.is_empty())
    });
    // Native gallery import can win the same hash or fill the final slot while
    // the file is copied. Only the winning row keeps its own original and frame.
    if !matches!(saved, Ok(true)) {
        let _ = std::fs::remove_file(candidate.file_path);
        let _ = std::fs::remove_file(candidate.thumb_path);
    }
    saved.map(|_| ())
}

#[cfg(test)]
mod vision_tests {
    use std::future;

    use super::*;

    #[tokio::test]
    async fn ai_library_uses_the_next_visual_card_after_a_provider_rejects_images() {
        let mut calls = Vec::new();
        let mut rate = Rate {
            next: Instant::now(),
            attempts: HashMap::new(),
        };
        let labels = rate
            .try_providers("frame", [0, 1, 2], |card, frame| {
                calls.push(card);
                assert_eq!(frame, "frame");
                future::ready(match card {
                    0 => Err((400, "不支持图片".into())),
                    1 => Ok(Some(Labels {
                        emotion: "开心".into(),
                        vibe: "软萌猫狗".into(),
                        description: "小猫开怀大笑".into(),
                        tags: vec!["偷笑".into()],
                    })),
                    _ => panic!("The successful result must stop the sweep"),
                })
            })
            .await
            .unwrap();
        assert_eq!(calls, [0, 1]);
        assert_eq!(labels.description, "小猫开怀大笑");
    }
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use std::fs;

    fn card(id: &str, temperament: &str) -> CharacterCardDto {
        CharacterCardDto {
            id: id.into(),
            name: id.into(),
            character_setting: temperament.into(),
            ..CharacterCardDto::default()
        }
    }

    fn save_exposure(store: &Store, message: &str, media: &StickerMediaDto, from: Option<&str>) {
        store.write_with(|tx| {
            tx.execute(
                "INSERT INTO group_messages(group_id,position,message_id,sender_card_id,sender_name,content,
                    mentions_json,sticker_media_json,sent_at_ms,local_date,local_offset_minutes,turn_id,search_terms)
                 VALUES('g',(SELECT count(*)+1 FROM group_messages),?1,?2,'name','哈哈',
                   '{}',?3,2,'2026-12-08',540,?1,'')",
                params![message, from, serde_json::to_string(media)?],
            )?;
            Ok(())
        }).unwrap();
    }

    #[test]
    fn delivered_group_stickers_spread_by_taste_dedup_and_keep_the_source() {
        let root = std::env::temp_dir().join(crate::background_inbox::unique_id("group_pockets"));
        let store = Store::at(&root.join("core")).unwrap();
        let original = root.join("source.gif");
        let frame = root.join("source.png");
        fs::write(&original, b"GIF89a").unwrap();
        fs::write(&frame, b"\x89PNG\r\n\x1a\n").unwrap();
        let sticker = |hash: usize| StickerMediaDto {
            sticker_id: None,
            file_path: original.to_string_lossy().into_owned(),
            thumb_path: frame.to_string_lossy().into_owned(),
            mime_type: "image/gif".into(),
            is_animated: true,
            width: 24,
            height: 24,
            sha256: format!("{hash:064x}"),
            description: Some("小猫偷笑".into()),
        };
        let label = Labels {
            emotion: "开心".into(),
            vibe: "软萌猫狗".into(),
            description: "小猫偷笑".into(),
            tags: vec!["哈哈".into()],
        };
        let bob = card("bob", "活泼，喜欢可爱萌宠。");
        let cold = card("cold", "高冷，讨厌软萌猫狗。");
        store.write_with(|tx| {
            tx.execute_batch(
                "INSERT INTO chat_groups(group_id,name,created_at_ms,updated_at_ms) VALUES('g','Photo club',1,1);
                 INSERT INTO chat_group_members(group_id,card_id,nickname,role_summary,joined_at_ms) VALUES
                    ('g','alice','Alice','',1),('g','bob','Bob','',1),
                    ('g','cold','Cold','',1),('g','late','Late','',3);",
            )?;
            Ok(())
        }).unwrap();

        let user = sticker(1);
        save_exposure(&store, "user_msg", &user, None);
        let user_observation = store
            .read_with(|tx| GroupExposure::load(tx, "g".into(), "user_msg".into()))
            .unwrap()
            .unwrap();
        let audience = [
            card("alice", "温柔"),
            bob.clone(),
            cold.clone(),
            card("late", "活泼"),
        ];
        share_group_sticker(&store, &user_observation, &audience, &label, || 0.1).unwrap();
        share_group_sticker(&store, &user_observation, &audience, &label, || 0.1).unwrap();

        let ai = sticker(2);
        store
            .write_with(|tx| {
                let imported = media::copy_into_ai(&ai, store.data_dir())?;
                let id = imported.sticker_id.clone();
                add(tx, StickerLibraryScope::Ai, vec![imported])?;
                tag_ai(tx, &id, &label)
            })
            .unwrap();
        save_exposure(&store, "ai_msg", &ai, Some("alice"));
        let ai_observation = store
            .read_with(|tx| GroupExposure::load(tx, "g".into(), "ai_msg".into()))
            .unwrap()
            .unwrap();
        share_group_sticker(&store, &ai_observation, &audience, &label, || 0.1).unwrap();

        store
            .read_with(|tx| {
                let mut query = tx.prepare(
                    "SELECT card_id,stolen_from,stolen_at_ms FROM role_sticker_pocket
                 ORDER BY card_id,stolen_from",
                )?;
                let pockets = query
                    .query_map([], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, i64>(2)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                assert_eq!(
                    pockets,
                    [
                        ("alice".into(), "user".into(), 2),
                        ("bob".into(), "alice".into(), 2),
                        ("bob".into(), "user".into(), 2),
                    ]
                );
                assert_eq!(super::super::list(tx, StickerLibraryScope::Ai)?.len(), 2);
                assert!(super::super::list(tx, StickerLibraryScope::User)?.is_empty());
                Ok(())
            })
            .unwrap();
        let cleared = sticker(3);
        save_exposure(&store, "clear_msg", &cleared, None);
        let stale = store
            .read_with(|tx| GroupExposure::load(tx, "g".into(), "clear_msg".into()))
            .unwrap()
            .unwrap();
        store
            .write_with(|tx| {
                tx.execute("DELETE FROM group_messages", [])?;
                Ok(())
            })
            .unwrap();
        share_group_sticker(&store, &stale, &audience, &label, || 0.1).unwrap();
        assert!(store
            .read_with(|tx| ai_id(tx, &cleared.sha256))
            .unwrap()
            .is_none());

        drop(store);
        fs::remove_dir_all(root).unwrap();
    }
}
