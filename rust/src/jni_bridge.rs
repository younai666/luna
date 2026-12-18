use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;

use serde::Serialize;
use serde_json::json;
use zeroize::Zeroizing;

use crate::api::group_chat::proactive as group_proactive;
use crate::api::provider_config::{
    all_character_cards_snapshot, character_reply_context, display_name_for_card,
    ensure_headless_storage, HeadlessVaultGuard,
};
use crate::background_inbox::{
    execute_detached_job, finalize_inbox_media_internal, get_detached_job_status_internal,
    register_detached_job, stop_detached_job,
};
use crate::memory::Store;
use crate::proactive_engine::{execute_proactive_tick, load_proactive_state, ProactiveTickAction};

static HEADLESS_RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    if let Some(rt) = HEADLESS_RUNTIME.get() {
        return Ok(rt);
    }
    let built = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("luna-headless")
        .build()
        .map_err(|e| format!("初始化后台运行时失败：{e}"))?;
    let _ = HEADLESS_RUNTIME.set(built);
    HEADLESS_RUNTIME
        .get()
        .ok_or_else(|| "无法获取后台运行时".to_string())
}

fn json_err(msg: &str) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "ok": false,
        "error_message": msg,
    }))
    .unwrap_or_else(|_| b"{\"ok\":false}".to_vec())
}

fn json_ok<T: Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_else(|e| json_err(&e.to_string()))
}

pub(crate) fn jni_exec_detached_job(
    storage_dir: &[u8],
    text_vault: &[u8],
    image_vault: &[u8],
    job_id: &[u8],
) -> Vec<u8> {
    let Ok(dir) = std::str::from_utf8(storage_dir) else {
        return json_err("存储路径编码无效");
    };
    let Ok(id) = std::str::from_utf8(job_id) else {
        return json_err("任务 ID 编码无效");
    };
    let _vault_guard = match HeadlessVaultGuard::enter(text_vault, image_vault) {
        Ok(g) => g,
        Err(e) => return json_err(&e),
    };
    let rt = match runtime() {
        Ok(rt) => rt,
        Err(e) => return json_err(&e),
    };
    match rt.block_on(execute_detached_job(dir, id)) {
        Ok(res) => json_ok(&res),
        Err(e) => json_err(&e),
    }
}

pub(crate) fn jni_exec_proactive_tick(
    storage_dir: &[u8],
    text_vault: &[u8],
    image_vault: &[u8],
    card_id: &[u8],
    now_ms: i64,
    local_offset_minutes: i32,
) -> Vec<u8> {
    let Ok(dir) = std::str::from_utf8(storage_dir) else {
        return json_err("存储路径编码无效");
    };
    let Ok(cid) = std::str::from_utf8(card_id) else {
        return json_err("角色 ID 编码无效");
    };
    if let Err(e) = ensure_headless_storage(dir) {
        return json_err(&e);
    }
    let _vault_guard = match HeadlessVaultGuard::enter(text_vault, image_vault) {
        Ok(g) => g,
        Err(e) => return json_err(&e),
    };
    let store = match Store::current() {
        Ok(s) => s,
        Err(e) => return json_err(&e.to_string()),
    };
    let Some((card, _)) = character_reply_context(Some(cid.trim())) else {
        return json_err("未找到对应的角色卡");
    };
    let rt = match runtime() {
        Ok(rt) => rt,
        Err(e) => return json_err(&e),
    };
    let outcome = rt.block_on(execute_proactive_tick(
        &store,
        &card,
        now_ms,
        local_offset_minutes,
    ));
    let action_str = match outcome.action {
        ProactiveTickAction::Sent => "sent",
        ProactiveTickAction::Skip => "skip",
        ProactiveTickAction::Error => "error",
    };
    json_ok(&json!({
        "ok": outcome.action != ProactiveTickAction::Error,
        "action": action_str,
        "skip_reason": outcome.skip_reason,
        "event_id": outcome.event_id,
        "card_id": outcome.card_id,
        "conversation_id": outcome.conversation_id,
        "display_name": outcome.display_name,
        "avatar_path": outcome.avatar_path,
        "bubbles": outcome.bubbles,
        "delivery_timing": outcome.delivery_timing,
        "next_wake_epoch_ms": outcome.next_wake_epoch_ms,
        "error_message": outcome.error_message,
    }))
}

fn dream(
    storage: &[u8],
    id: &[u8],
    vault: Option<&[u8]>,
    at: i64,
    offset: i32,
) -> crate::memory::DbResult<serde_json::Value> {
    let id = std::str::from_utf8(id)?;
    if vault.is_some() {
        ensure_headless_storage(std::str::from_utf8(storage)?)?;
    }
    let Some((card, _)) = character_reply_context(Some(id)) else {
        return Ok(json!({"ok":true})); // Removed while queued.
    };
    let Some(text) = vault else {
        let delay = Store::current()?.dream_delay(&card, at, offset)?;
        return Ok(json!({"ok":true, "delay_ms":delay}));
    };
    let _guard = HeadlessVaultGuard::enter(text, &[])?;
    let today = crate::living_timeline::resolve_local_clock(at, offset).local_date;
    // Rebuild from current sources under the same per-card flight as manual refresh.
    let changed = runtime()?.block_on(crate::memory::reflect(card.id, today, true, false, true, None))?;
    Ok(json!({"ok":true, "changed":changed}))
}

pub(crate) fn jni_list_proactive_schedules(
    storage_dir: &[u8],
    now_ms: i64,
    local_offset_minutes: i32,
) -> Vec<u8> {
    let Ok(dir) = std::str::from_utf8(storage_dir) else {
        return json_err("存储路径编码无效");
    };
    if let Err(e) = ensure_headless_storage(dir) {
        return json_err(&e);
    }
    let store = match Store::current() {
        Ok(s) => s,
        Err(e) => return json_err(&e.to_string()),
    };
    let cards = all_character_cards_snapshot();
    let mut schedules = Vec::with_capacity(cards.len());
    for card in cards {
        if let Ok(state) = load_proactive_state(&store, &card.id) {
            schedules.push(json!({
                "card_id": card.id,
                "enabled": state.enabled,
                "next_wake_epoch_ms": state.next_wake_at_ms,
                "display_name": display_name_for_card(&card),
                "avatar_path": card.avatar_path,
            }));
        }
    }
    let group_schedules =
        match group_proactive::restore_schedules(&store, now_ms, local_offset_minutes) {
            Ok(configs) => configs
                .into_iter()
                .map(|config| {
                    json!({
                        "group_id": config.group_id,
                        "enabled": config.enabled,
                        "next_wake_at_ms": config.next_step_at_ms.or(config.next_wake_at_ms),
                    })
                })
                .collect::<Vec<_>>(),
            Err(error) => return json_err(&error.to_string()),
        };
    json_ok(&json!({
        "ok": true,
        "schedules": schedules,
        "group_schedules": group_schedules,
    }))
}

pub(crate) fn jni_exec_group_proactive_tick(
    storage_dir: &[u8],
    text_vault: &[u8],
    image_vault: &[u8],
    group_id: &[u8],
    wave_id: &[u8],
    now_ms: i64,
    local_offset_minutes: i32,
) -> Vec<u8> {
    let (Ok(dir), Ok(group), Ok(wave)) = (
        std::str::from_utf8(storage_dir),
        std::str::from_utf8(group_id),
        std::str::from_utf8(wave_id),
    ) else {
        return json_err("群聊后台参数编码无效");
    };
    if let Err(error) = ensure_headless_storage(dir) {
        return json_err(&error);
    }
    let _vault_guard = match HeadlessVaultGuard::enter(text_vault, image_vault) {
        Ok(guard) => guard,
        Err(error) => return json_err(&error),
    };
    let store = match Store::current() {
        Ok(store) => store,
        Err(error) => return json_err(&error.to_string()),
    };
    let rt = match runtime() {
        Ok(rt) => rt,
        Err(error) => return json_err(&error),
    };
    match rt.block_on(group_proactive::tick(
        &store,
        group,
        wave,
        now_ms,
        local_offset_minutes,
    )) {
        Ok(result) => json_ok(&result),
        Err(error) => json_err(&error.to_string()),
    }
}

pub(crate) fn jni_load_group_proactive_schedule(
    storage_dir: &[u8],
    group_id: &[u8],
    now_ms: i64,
    local_offset_minutes: i32,
) -> Vec<u8> {
    let (Ok(dir), Ok(group)) = (
        std::str::from_utf8(storage_dir),
        std::str::from_utf8(group_id),
    ) else {
        return json_err("群聊后台参数编码无效");
    };
    if let Err(error) = ensure_headless_storage(dir) {
        return json_err(&error);
    }
    match Store::current()
        .and_then(|store| group_proactive::load_config(&store, group, now_ms, local_offset_minutes))
    {
        Ok(config) => json_ok(&json!({
            "ok": true,
            "enabled": config.enabled,
            "wave_id": config.active_wave_id,
            "typing_name": config.typing_name,
            "next_step_at_ms": config.next_step_at_ms,
            "next_wake_at_ms": config.next_wake_at_ms,
        })),
        Err(error) => json_err(&error.to_string()),
    }
}

pub(crate) fn jni_get_detached_job_status(storage_dir: &[u8], job_id: &[u8]) -> Vec<u8> {
    let Ok(dir) = std::str::from_utf8(storage_dir) else {
        return json_err("存储路径编码无效");
    };
    let Ok(jid) = std::str::from_utf8(job_id) else {
        return json_err("任务 ID 编码无效");
    };
    if let Err(e) = ensure_headless_storage(dir) {
        return json_err(&e);
    }
    let store = match Store::current() {
        Ok(s) => s,
        Err(e) => return json_err(&e.to_string()),
    };
    match get_detached_job_status_internal(&store, jid.trim()) {
        Ok(Some(status)) => json_ok(&json!({
            "ok": true,
            "found": true,
            "job_id": status.job_id,
            "kind": status.kind,
            "card_id": status.card_id,
            "conversation_id": status.conversation_id,
            "reply_turn_id": status.reply_turn_id,
            "status": status.status,
            "error_message": status.error_message,
            "created_at_ms": status.created_at_ms,
            "updated_at_ms": status.updated_at_ms,
        })),
        Ok(None) => json_ok(&json!({
            "ok": true,
            "found": false,
        })),
        Err(e) => json_err(&e),
    }
}

pub(crate) fn jni_finalize_inbox_media(
    storage_dir: &[u8],
    event_id: &[u8],
    final_path: &[u8],
) -> Vec<u8> {
    let Ok(dir) = std::str::from_utf8(storage_dir) else {
        return json_err("存储路径编码无效");
    };
    let Ok(eid) = std::str::from_utf8(event_id) else {
        return json_err("事件 ID 编码无效");
    };
    let Ok(path) = std::str::from_utf8(final_path) else {
        return json_err("媒体路径编码无效");
    };
    if let Err(e) = ensure_headless_storage(dir) {
        return json_err(&e);
    }
    let store = match Store::current() {
        Ok(s) => s,
        Err(e) => return json_err(&e.to_string()),
    };
    match finalize_inbox_media_internal(&store, Some(Path::new(dir.trim())), eid.trim(), path) {
        Ok(updated) => json_ok(&json!({ "ok": true, "updated": updated })),
        Err(e) => json_err(&e),
    }
}

// ============================================================================
// Raw JNI C-ABI bindings matching Android NDK `jni.h` JNINativeInterface slots
// ============================================================================

pub(crate) type JniEnv = *const *const *const c_void;
pub(crate) type Jobject = *mut c_void;
pub(crate) type JbyteArray = *mut c_void;
type Jsize = i32;

const SLOT_GET_ARRAY_LENGTH: usize = 171;
const SLOT_NEW_BYTE_ARRAY: usize = 176;
const SLOT_GET_BYTE_ARRAY_REGION: usize = 200;
const SLOT_SET_BYTE_ARRAY_REGION: usize = 208;

unsafe fn read_jbyte_array(env: JniEnv, arr: JbyteArray) -> Zeroizing<Vec<u8>> {
    if env.is_null() || arr.is_null() {
        return Zeroizing::new(Vec::new());
    }
    let vtable = *env;
    let get_len: unsafe extern "system" fn(JniEnv, JbyteArray) -> Jsize =
        std::mem::transmute(*vtable.add(SLOT_GET_ARRAY_LENGTH));
    let len = get_len(env, arr);
    if len <= 0 {
        return Zeroizing::new(Vec::new());
    }
    let mut buf = Zeroizing::new(vec![0u8; len as usize]);
    let get_region: unsafe extern "system" fn(JniEnv, JbyteArray, Jsize, Jsize, *mut i8) =
        std::mem::transmute(*vtable.add(SLOT_GET_BYTE_ARRAY_REGION));
    get_region(env, arr, 0, len, buf.as_mut_ptr().cast::<i8>());
    buf
}

unsafe fn write_jbyte_array(env: JniEnv, data: &[u8]) -> JbyteArray {
    if env.is_null() {
        return std::ptr::null_mut();
    }
    let vtable = *env;
    let new_arr: unsafe extern "system" fn(JniEnv, Jsize) -> JbyteArray =
        std::mem::transmute(*vtable.add(SLOT_NEW_BYTE_ARRAY));
    let len = i32::try_from(data.len()).unwrap_or(0);
    let out = new_arr(env, len);
    if out.is_null() || len == 0 {
        return out;
    }
    let set_region: unsafe extern "system" fn(JniEnv, JbyteArray, Jsize, Jsize, *const i8) =
        std::mem::transmute(*vtable.add(SLOT_SET_BYTE_ARRAY_REGION));
    set_region(env, out, 0, len, data.as_ptr().cast::<i8>());
    out
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeExecuteDetachedJob(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    text_vault_json: JbyteArray,
    image_vault_json: JbyteArray,
    job_id: JbyteArray,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let text_vault = read_jbyte_array(env, text_vault_json);
    let image_vault = read_jbyte_array(env, image_vault_json);
    let job = read_jbyte_array(env, job_id);
    let res = jni_exec_detached_job(&dir, &text_vault, &image_vault, &job);
    write_jbyte_array(env, &res)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeDream(
    env: JniEnv,
    _class: Jobject,
    storage: JbyteArray,
    card: JbyteArray,
    text_vault: JbyteArray,
    now_ms: i64,
    offset: i32,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage);
    let id = read_jbyte_array(env, card);
    let text = read_jbyte_array(env, text_vault);
    let vault = (!text_vault.is_null()).then_some(text.as_slice());
    let response = match dream(&dir, &id, vault, now_ms, offset) {
        Ok(result) => json_ok(&result),
        Err(error) => json_err(&error.to_string()),
    };
    write_jbyte_array(env, &response)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeExecuteProactiveTick(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    text_vault_json: JbyteArray,
    image_vault_json: JbyteArray,
    card_id: JbyteArray,
    now_ms: i64,
    local_offset_minutes: i32,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let text_vault = read_jbyte_array(env, text_vault_json);
    let image_vault = read_jbyte_array(env, image_vault_json);
    let cid = read_jbyte_array(env, card_id);
    let res = jni_exec_proactive_tick(
        &dir,
        &text_vault,
        &image_vault,
        &cid,
        now_ms,
        local_offset_minutes,
    );
    write_jbyte_array(env, &res)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeExecuteGroupProactiveTick(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    text_vault_json: JbyteArray,
    image_vault_json: JbyteArray,
    group_id: JbyteArray,
    wave_id: JbyteArray,
    now_ms: i64,
    local_offset_minutes: i32,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let text_vault = Zeroizing::new(read_jbyte_array(env, text_vault_json));
    let image_vault = Zeroizing::new(read_jbyte_array(env, image_vault_json));
    let group = read_jbyte_array(env, group_id);
    let wave = read_jbyte_array(env, wave_id);
    let result = jni_exec_group_proactive_tick(
        &dir,
        &text_vault,
        &image_vault,
        &group,
        &wave,
        now_ms,
        local_offset_minutes,
    );
    write_jbyte_array(env, &result)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeLoadGroupProactiveSchedule(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    group_id: JbyteArray,
    now_ms: i64,
    local_offset_minutes: i32,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let group = read_jbyte_array(env, group_id);
    let result = jni_load_group_proactive_schedule(&dir, &group, now_ms, local_offset_minutes);
    write_jbyte_array(env, &result)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeRegisterDetachedJob(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    job_id: JbyteArray,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let id = read_jbyte_array(env, job_id);
    let res = match (std::str::from_utf8(&dir), std::str::from_utf8(&id)) {
        (Ok(dir), Ok(id)) => match register_detached_job(dir, id) {
            Ok(ready) => json_ok(&json!({"ok": true, "ready_to_type_ms": ready})),
            Err(error) => json_err(&error),
        },
        _ => json_err("后台任务参数编码无效"),
    };
    write_jbyte_array(env, &res)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeStopDetachedJob(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    job_id: JbyteArray,
    error: JbyteArray,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let id = read_jbyte_array(env, job_id);
    let error = read_jbyte_array(env, error);
    let res = match (
        std::str::from_utf8(&dir),
        std::str::from_utf8(&id),
        std::str::from_utf8(&error),
    ) {
        (Ok(dir), Ok(id), Ok(error)) => match stop_detached_job(dir, id, error) {
            Ok(()) => json_ok(&json!({"ok": true})),
            Err(error) => json_err(&error),
        },
        _ => json_err("后台任务参数编码无效"),
    };
    write_jbyte_array(env, &res)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeListProactiveSchedules(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    now_ms: i64,
    local_offset_minutes: i32,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let res = jni_list_proactive_schedules(&dir, now_ms, local_offset_minutes);
    write_jbyte_array(env, &res)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeGetDetachedJobStatus(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    job_id: JbyteArray,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let jid = read_jbyte_array(env, job_id);
    let res = jni_get_detached_job_status(&dir, &jid);
    write_jbyte_array(env, &res)
}

#[no_mangle]
pub unsafe extern "system" fn Java_com_luna_luna_LunaNativeBridge_nativeFinalizeInboxMedia(
    env: JniEnv,
    _class: Jobject,
    storage_dir: JbyteArray,
    event_id: JbyteArray,
    final_path: JbyteArray,
) -> JbyteArray {
    let dir = read_jbyte_array(env, storage_dir);
    let eid = read_jbyte_array(env, event_id);
    let path = read_jbyte_array(env, final_path);
    let res = jni_finalize_inbox_media(&dir, &eid, &path);
    write_jbyte_array(env, &res)
}
