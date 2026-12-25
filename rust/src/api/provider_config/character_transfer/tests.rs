use super::*;

fn card(name: &str) -> CharacterCardDto {
    CharacterCardDto {
        name: name.into(),
        description: "便笺简介".into(),
        character_setting: "你是 {{char}}，一位制表师。\n保留原稿的空格。 ".into(),
        opening_statement: "我们开始吧，{{char}}。".into(),
        remark_name: "小钟".into(),
        chat_style: "简短，句尾留白".into(),
        advanced_prompt: "保持第二人称".into(),
        marks: "角色备注".into(),
        scene: "蓝门后的小店".into(),
        relationship_baseline: "初识的街坊，熟了才会留一杯热茶。".into(),
        ..CharacterCardDto::default()
    }
}

fn mask() -> Vec<u8> {
    let mut pixels = vec![0; 128 * 128];
    for row in &mut pixels.as_chunks_mut::<128>().0[32..96] {
        row[55..72].fill(255);
    }
    pixels
}

fn sample_png(keyword: &str, payload: &str, utf8: bool) -> Vec<u8> {
    let mut output = Vec::new();
    let mut encoder = png::Encoder::new(&mut output, 2, 1);
    encoder.set_color(png::ColorType::Rgb);
    if utf8 {
        encoder
            .add_itxt_chunk(keyword.into(), payload.into())
            .unwrap();
    } else {
        encoder
            .add_text_chunk(keyword.into(), payload.into())
            .unwrap();
    }
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(&[0, 80, 140, 240, 20, 30]).unwrap();
    writer.finish().unwrap();
    output
}

#[test]
fn native_png_roundtrip_preserves_fields_and_avatar_pixels_without_private_state() {
    let mut original = card("余白");
    original.avatar_path = "/private/luna_avatars/source.png".into();
    let input = sample_png("other", "API key or other private metadata", false);
    let output = encode_card(CharacterCardExportSourceDto {
        card: original.clone(),
        artwork: input,
    })
    .unwrap();
    let mut reader = png::Decoder::new(Cursor::new(&output)).read_info().unwrap();
    reader.finish().unwrap();
    let [chunk] = reader.info().uncompressed_latin1_text.as_slice() else {
        panic!("one chara chunk expected")
    };
    assert_eq!(chunk.keyword, "chara");
    let json: serde_json::Value =
        serde_json::from_slice(&general_purpose::STANDARD.decode(&chunk.text).unwrap()).unwrap();
    assert_eq!(json["spec"], "chara_card_v2");
    assert_eq!(json["data"]["scenario"], original.scene);
    assert_eq!(json["data"]["first_mes"], original.opening_statement);
    assert_eq!(
        json["data"]["extensions"]["luna"]["relationship_baseline"],
        original.relationship_baseline
    );
    assert_eq!(json["data"]["extensions"]["luna"]["marks"], original.marks);
    for excluded in [
        "avatar_path",
        "API key",
        "endpoint",
        "models",
        "luna_default",
        "is_default",
    ] {
        assert!(!json.to_string().contains(excluded));
    }
    let imported = decode_document(&output).unwrap();
    original.avatar_path.clear();
    original.id.clear();
    original.is_default = false;
    assert_eq!(imported.card, original);
    let (_, pixels) = decode_export_artwork(&imported.avatar_png).unwrap();
    assert_eq!(pixels, [0, 80, 140, 240, 20, 30]);
}

#[test]
fn placeholder_contains_the_initial_and_restores_the_absence_of_a_custom_avatar() {
    let source = CharacterCardExportSourceDto {
        card: card("小钟"),
        artwork: mask(),
    };
    let png = encode_card(source).unwrap();
    let (shape, pixels) = decode_export_artwork(&png).unwrap();
    assert_eq!((shape.width, shape.height), (128, 128));
    assert_ne!(
        &pixels[0..3],
        &pixels[(64 * 128 + 64) * 3..(64 * 128 + 65) * 3]
    );
    let imported = decode_document(&png).unwrap();
    assert!(imported.avatar_png.is_empty());
    assert_eq!(imported.card.name, "小钟");
}

#[test]
fn external_v2_and_v3_png_and_json_map_role_macros_and_text() {
    for (version, key, utf8) in [("2", "chara", false), ("3", "CCv3", true)] {
        let doc = serde_json::json!({
            "spec": format!("chara_card_v{version}"), "spec_version": format!("{version}.0"),
            "data": {
                "name": "阿星", "description": "{{char}} 修理旧表。",
                "personality": "{{char}} 守时。", "first_mes": "我是 {{char}}。",
                "scenario": "钟楼里，{{char}} 等你。", "mes_example": "{{char}}：走吧。",
                "system_prompt": "保持 {{char}} 的视角。",
            }
        })
        .to_string();
        let png = sample_png(key, &general_purpose::STANDARD.encode(&doc), utf8);
        for (bytes, has_avatar) in [(doc.as_bytes(), false), (png.as_slice(), true)] {
            let imported = decode_document(bytes).unwrap();
            assert_eq!(
                imported.card.character_setting,
                "阿星 修理旧表。\n\n阿星 守时。"
            );
            assert_eq!(imported.card.opening_statement, "我是 阿星。");
            assert_eq!(imported.card.scene, "钟楼里，阿星 等你。");
            assert_eq!(imported.card.chat_style, "阿星：走吧。");
            assert_eq!(imported.card.advanced_prompt, "保持 阿星 的视角。");
            assert_eq!(imported.card.relationship_baseline, "");
            assert_eq!(!imported.avatar_png.is_empty(), has_avatar);
        }
    }
    let plain =
        decode_document(r#"{"name":"夜雨","description":"{{char}} 喜欢雨声。"}"#.as_bytes())
            .unwrap();
    assert_eq!(plain.card.description, "夜雨 喜欢雨声。");

    // Native V3 PNG and JSON round-trip preserves relationship_baseline, opening_statement, and mes_example.
    let v3_doc = serde_json::json!({
        "spec": "chara_card_v3",
        "spec_version": "3.0",
        "data": {
            "name": "钟声",
            "first_mes": "你好，我是钟声。",
            "mes_example": "钟声：先坐吧。",
            "extensions": {
                "luna": {
                    "description": "修表人",
                    "character_setting": "你是钟声，安静耐心。",
                    "relationship_baseline": "刚认识，熟了才爱讲冷笑话。",
                    "chat_style": "简短随性。\n“齿轮慢了半拍。”",
                    "scene": "靠街的小工坊"
                }
            }
        }
    })
    .to_string();
    let v3_png = sample_png("ccv3", &general_purpose::STANDARD.encode(&v3_doc), true);
    for bytes in [v3_doc.as_bytes(), v3_png.as_slice()] {
        let imported = decode_document(bytes).unwrap();
        assert_eq!(imported.card.opening_statement, "你好，我是钟声。");
        assert_eq!(
            imported.card.relationship_baseline,
            "刚认识，熟了才爱讲冷笑话。"
        );
        assert_eq!(imported.card.chat_style, "简短随性。\n“齿轮慢了半拍。”");
    }
    // External card without extensions.luna maps mes_example -> chat_style without losing first_mes.
    let v3_external = serde_json::json!({
        "spec": "chara_card_v3",
        "spec_version": "3.0",
        "data": {
            "name": "阿川",
            "first_mes": "晚上好。",
            "mes_example": "阿川：刚下班。"
        }
    })
    .to_string();
    let ext = decode_document(v3_external.as_bytes()).unwrap();
    assert_eq!(ext.card.opening_statement, "晚上好。");
    assert_eq!(ext.card.chat_style, "阿川：刚下班。");
    assert_eq!(ext.card.relationship_baseline, "");
}

#[test]
fn zip_roundtrip_keeps_same_name_cards_and_accepts_deflated_json() {
    let artifact = export(
        vec![
            CharacterCardExportSourceDto {
                card: card("小钟"),
                artwork: mask(),
            },
            CharacterCardExportSourceDto {
                card: card("小钟"),
                artwork: mask(),
            },
        ],
        true,
    )
    .unwrap();
    let cards = read_archive(&artifact.bytes).unwrap();
    assert_eq!(cards.len(), 2);
    assert!(cards
        .iter()
        .all(|item| item.card.name == "小钟" && item.card.scene == "蓝门后的小店"));

    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .start_file(
            "nested/card.json",
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
    writer
        .write_all(br#"{"name":"Mira","description":"Quiet."}"#)
        .unwrap();
    let deflated = writer.finish().unwrap().into_inner();
    assert_eq!(read_archive(&deflated).unwrap()[0].card.name, "Mira");
}

#[test]
fn damaged_files_report_the_failing_format() {
    assert!(decode_document(PNG).err().unwrap().contains("PNG"));
    assert!(decode_document(&sample_png("other", "text", false))
        .err()
        .unwrap()
        .contains("未包含"));
    assert!(decode_document(&sample_png("chara", "???", false))
        .err()
        .unwrap()
        .contains("Base64"));
    assert!(decode_document(&[0xff, 0xfe, 0xfe])
        .err()
        .unwrap()
        .contains("UTF-8"));
    assert!(decode_document(br#"{"name":"not a card"}"#)
        .err()
        .unwrap()
        .contains("设定"));
    assert!(decode_document(br#"{"spec":"chara_card_v3","name":"missing data"}"#).is_err());
    assert!(read_archive(b"PK\x03\x04").err().unwrap().contains("ZIP"));
    let empty = ZipWriter::new(Cursor::new(Vec::new()))
        .finish()
        .unwrap()
        .into_inner();
    assert!(read_archive(&empty).err().unwrap().contains("没有可导入"));
}

#[test]
fn import_commits_new_ids_and_inherits_the_active_text_configuration() {
    use super::super::storage::{init_storage, state_mutex, STATE_TEST_LOCK, STORAGE_DIR};

    let _lock = STATE_TEST_LOCK.lock().unwrap();
    let old_dir = storage_dir_clone();
    let old_state = state_mutex().lock().unwrap().clone();
    let root = std::env::temp_dir().join(new_card_id().unwrap());
    let data_dir = root.to_string_lossy().into_owned();
    init_storage(data_dir.clone()).unwrap();
    let original = update_state(|state| {
        state.default_models.primary_model = "active-text".into();
        state.default_models.image_provider.primary_model = "active-image".into();
        state.default_models.text_key_slot = Some("text-slot".into());
        state.default_models.image_key_slot = Some("image-slot".into());
        Ok(state.character_cards[0].clone())
    })
    .unwrap();
    let png = sample_png("other", "omitted", false);
    let imported = import(vec![
        CharacterCardImportDto {
            card: card(&original.name),
            avatar_png: png.clone(),
        },
        CharacterCardImportDto {
            card: card(&original.name),
            avatar_png: Vec::new(),
        },
    ])
    .unwrap();
    init_storage(data_dir).unwrap();
    let observed = state_mutex().lock().unwrap().clone();
    let avatar = fs::read(&imported.cards[1].avatar_path).unwrap();
    *STORAGE_DIR.lock().unwrap() = old_dir;
    *state_mutex().lock().unwrap() = old_state;
    fs::remove_dir_all(root).unwrap();

    assert_eq!(imported.active_card_id, original.id);
    assert_eq!(observed.character_cards[0], original);
    assert_eq!(observed.character_cards, imported.cards);
    assert_eq!(avatar, png);
    assert_ne!(imported.cards[1].id, imported.cards[2].id);
    for card in &imported.cards[1..] {
        assert!(!card.is_default);
        let models = observed.models_for(Some(&card.id)).unwrap();
        assert_eq!(models.primary_model, "active-text");
        assert_eq!(models.text_key_slot.as_deref(), Some("text-slot"));
        assert_eq!(models.image_provider.primary_model, "");
        assert_eq!(models.image_key_slot.as_deref(), Some(""));
    }
}
