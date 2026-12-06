use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use wit_bindgen::FutureReader;

wit_bindgen::generate!({
    path: "wit",
    world: "psys-world-v3",
    generate_all,
});

use crate::astrobox::psys_host::{
    device, interconnect, register, thirdpartyapp, timer,
    ui_v3::{self, Element, ElementType, Event as UiEvent, FlexDirection},
};
use crate::exports::astrobox::psys_plugin::{
    event_v3::{self, EventType},
    lifecycle,
};

const TARGET_PACKAGE: &str = "com.custom.quicknote";
const TARGET_PAGE: &str = "pages/index";
const MAX_FRAME_BYTES: usize = 512;
const RETRY_DELAY_FIRST_MS: u64 = 1500;
const RETRY_DELAY_SECOND_MS: u64 = 2000;

const EV_INPUT: &str = "note_input";
const EV_SEND: &str = "btn_send";
const EV_CLEAR: &str = "btn_clear";
const EV_REFRESH: &str = "btn_refresh";

#[derive(Clone)]
struct PendingDelivery {
    msg_id: String,
    addr: String,
    device_name: String,
    frames: Vec<String>,
    utf8_bytes: usize,
    wire_bytes: usize,
    retries_left: u8,
    timer_id: Option<u64>,
}

#[derive(Clone)]
struct PluginState {
    draft_text: String,
    status_text: String,
    status_color: String,
    device_addr: String,
    device_name: String,
    registered_addr: String,
    active_ui_id: Option<String>,
    active_card_id: Option<String>,
    is_sending: bool,
    last_msg_id: String,
    last_utf8_bytes: usize,
    last_chunk_count: usize,
    msg_counter: u64,
    pending: Option<PendingDelivery>,
}

impl Default for PluginState {
    fn default() -> Self {
        Self {
            draft_text: String::new(),
            status_text: "Готово к отправке".to_string(),
            status_color: "#9ca3af".to_string(),
            device_addr: String::new(),
            device_name: String::new(),
            registered_addr: String::new(),
            active_ui_id: None,
            active_card_id: None,
            is_sending: false,
            last_msg_id: String::new(),
            last_utf8_bytes: 0,
            last_chunk_count: 0,
            msg_counter: 0,
            pending: None,
        }
    }
}

static STATE: OnceLock<Mutex<PluginState>> = OnceLock::new();

fn state_lock() -> std::sync::MutexGuard<'static, PluginState> {
    STATE
        .get_or_init(|| Mutex::new(PluginState::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Default, Deserialize)]
struct UiPayload {
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Serialize)]
struct ChunkFrame<'a> {
    id: &'a str,
    index: usize,
    total: usize,
    data: &'a str,
}

#[derive(Serialize)]
struct ClearFrame<'a> {
    cmd: &'a str,
    id: &'a str,
}

struct ChunkBundle {
    msg_id: String,
    utf8_bytes: usize,
    wire_bytes: usize,
    frames: Vec<String>,
}

fn build_chunk_frames(text: &str, msg_counter: u64, max_frame_bytes: usize) -> ChunkBundle {
    let msg_id = format!("m{}", msg_counter);
    let utf8_bytes = text.len();

    if text.is_empty() {
        let frame = serde_json::to_string(&ChunkFrame {
            id: &msg_id,
            index: 0,
            total: 1,
            data: "",
        })
        .unwrap_or_default();
        let wire_bytes = frame.len();
        return ChunkBundle {
            msg_id,
            utf8_bytes: 0,
            wire_bytes,
            frames: vec![frame],
        };
    }

    let envelope_budget = serde_json::to_string(&ChunkFrame {
        id: &msg_id,
        index: 9999,
        total: 9999,
        data: "",
    })
    .map(|s| s.len())
    .unwrap_or(64);
    let max_data_json_bytes = max_frame_bytes.saturating_sub(envelope_budget).max(64);

    let mut chunks: Vec<String> = Vec::new();
    let mut current = String::new();

    for ch in text.chars() {
        current.push(ch);
        let encoded_len = serde_json::to_string(&current)
            .map(|s| s.len().saturating_sub(2))
            .unwrap_or(current.len());

        if encoded_len > max_data_json_bytes && current.chars().count() > 1 {
            current.pop();
            chunks.push(std::mem::take(&mut current));
            current.push(ch);
        }
    }

    if !current.is_empty() {
        chunks.push(current);
    }

    let total = chunks.len();
    let mut wire_bytes = 0usize;
    let mut frames = Vec::with_capacity(total);

    for (index, data) in chunks.iter().enumerate() {
        let frame = serde_json::to_string(&ChunkFrame {
            id: &msg_id,
            index,
            total,
            data,
        })
        .unwrap_or_default();
        wire_bytes += frame.len();
        frames.push(frame);
    }

    ChunkBundle {
        msg_id,
        utf8_bytes,
        wire_bytes,
        frames,
    }
}

fn extract_input_payload(payload_raw: &str) -> String {
    if let Ok(parsed) = serde_json::from_str::<UiPayload>(payload_raw) {
        if let Some(val) = parsed.value {
            return val;
        }
        if let Some(txt) = parsed.text {
            return txt;
        }
    }
    payload_raw.to_string()
}

fn cancel_pending_timer() {
    let old_timer = {
        let mut st = state_lock();
        st.pending.take().and_then(|p| p.timer_id)
    };
    if let Some(tid) = old_timer {
        let _ = wit_bindgen::block_on(timer::clear_timer(tid).into_future());
    }
}

fn launch_watch_app(addr: &str) {
    let info = thirdpartyapp::AppInfo {
        package_name: TARGET_PACKAGE.to_string(),
        fingerprint: Vec::new(),
        version_code: 0,
        can_remove: true,
        app_name: "QuickNote".to_string(),
    };
    let _ = wit_bindgen::block_on(thirdpartyapp::launch_qa(addr, &info, TARGET_PAGE).into_future());
}

fn send_frames(addr: &str, frames: &[String]) -> Option<usize> {
    for (idx, frame) in frames.iter().enumerate() {
        let res = wit_bindgen::block_on(
            interconnect::send_qaic_message(addr, TARGET_PACKAGE, frame).into_future(),
        );
        if res.is_err() {
            return Some(idx + 1);
        }
    }
    None
}

fn refresh_connected_device() -> bool {
    let devices = wit_bindgen::block_on(device::get_connected_device_list().into_future());
    if let Some(preferred) = devices
        .iter()
        .find(|d| {
            let lower = d.name.to_lowercase();
            lower.contains("band 10") || lower.contains("o66") || lower.contains("band")
        })
        .or_else(|| devices.first())
    {
        let addr = preferred.addr.clone();
        let name = if preferred.name.is_empty() {
            preferred.addr.clone()
        } else {
            preferred.name.clone()
        };

        let need_register = {
            let mut st = state_lock();
            st.device_addr = addr.clone();
            st.device_name = name;
            !addr.is_empty() && st.registered_addr != addr
        };

        if need_register {
            let reg_res = wit_bindgen::block_on(
                register::register_interconnect_recv(&addr, TARGET_PACKAGE).into_future(),
            );
            if reg_res.is_ok() {
                state_lock().registered_addr = addr;
            }
        }
        return true;
    }

    let mut st = state_lock();
    st.device_addr.clear();
    st.device_name.clear();
    false
}

fn build_main_ui(st: &PluginState) -> Element {
    let device_label = if !st.device_addr.is_empty() {
        format!("Устройство: {}", st.device_name)
    } else {
        "Устройство не подключено (подключите Band 10 в AstroBox)".to_string()
    };

    let device_color = if !st.device_addr.is_empty() {
        "#34d399"
    } else {
        "#f87171"
    };

    let meta_line = format!("Пакет: {}", TARGET_PACKAGE);

    let header = Element::new(ElementType::Div, None)
        .flex()
        .flex_direction(FlexDirection::Column)
        .gap(4)
        .width_full()
        .child(
            Element::new(ElementType::P, Some("QuickNote → Xiaomi Smart Band 10"))
                .text_color("#ffffff"),
        )
        .child(Element::new(ElementType::P, Some(&device_label)).text_color(device_color))
        .child(Element::new(ElementType::P, Some(&meta_line)).text_color("#9ca3af"));

    // Uncontrolled textarea: no re-render on keystrokes so iOS keyboard stays open.
    let input_area = Element::new(ElementType::Textarea, Some(&st.draft_text))
        .prop(
            "placeholder",
            "Вставьте или введите текст для Xiaomi Smart Band 10...",
        )
        .width_full()
        .height(220)
        .padding(12)
        .radius(12)
        .bg("#18181b")
        .text_color("#f4f4f5")
        .on(UiEvent::Input, EV_INPUT)
        .on(UiEvent::Change, EV_INPUT);

    let send_label = if st.is_sending {
        "Отправка..."
    } else {
        "Отправить на часы"
    };
    let send_bg = if st.is_sending { "#374151" } else { "#2563eb" };

    let mut send_btn = Element::new(ElementType::Button, Some(send_label))
        .width_full()
        .height(48)
        .padding(12)
        .radius(12)
        .bg(send_bg)
        .text_color("#ffffff")
        .on(UiEvent::Click, EV_SEND);
    if st.is_sending {
        send_btn = send_btn.disabled();
    }

    let mut clear_btn = Element::new(ElementType::Button, Some("Очистить"))
        .width_full()
        .height(44)
        .padding(10)
        .radius(12)
        .bg("#27272a")
        .text_color("#f87171")
        .on(UiEvent::Click, EV_CLEAR);
    if st.is_sending {
        clear_btn = clear_btn.disabled();
    }

    let refresh_btn = Element::new(ElementType::Button, Some("Проверить подключение"))
        .width_full()
        .height(40)
        .padding(8)
        .radius(10)
        .bg("#1f2937")
        .text_color("#d1d5db")
        .on(UiEvent::Click, EV_REFRESH);

    let actions = Element::new(ElementType::Div, None)
        .flex()
        .flex_direction(FlexDirection::Column)
        .gap(10)
        .width_full()
        .child(send_btn)
        .child(clear_btn)
        .child(refresh_btn);

    let status_card = Element::new(ElementType::Div, None)
        .flex()
        .flex_direction(FlexDirection::Column)
        .width_full()
        .padding(12)
        .radius(10)
        .bg("#111827")
        .child(Element::new(ElementType::P, Some(&st.status_text)).text_color(&st.status_color));

    Element::new(ElementType::Div, None)
        .flex()
        .flex_direction(FlexDirection::Column)
        .gap(12)
        .width_full()
        .padding(14)
        .child(header)
        .child(input_area)
        .child(actions)
        .child(status_card)
}

fn build_quick_card(st: &PluginState) -> Element {
    let badge = if !st.device_addr.is_empty() {
        st.device_name.as_str()
    } else {
        "Band 10 не подключён"
    };

    Element::new(ElementType::Div, None)
        .flex()
        .flex_direction(FlexDirection::Column)
        .gap(6)
        .width_full()
        .padding(10)
        .radius(12)
        .bg("#111827")
        .child(Element::new(ElementType::P, Some("QuickNote")).text_color("#ffffff"))
        .child(Element::new(ElementType::P, Some(badge)).text_color("#9ca3af"))
        .child(Element::new(ElementType::P, Some(&st.status_text)).text_color(&st.status_color))
}

fn render_active_views() {
    let snapshot = state_lock().clone();
    if let Some(ref ui_id) = snapshot.active_ui_id {
        ui_v3::render(ui_id, build_main_ui(&snapshot));
    }
    if let Some(ref card_id) = snapshot.active_card_id {
        ui_v3::render(card_id, build_quick_card(&snapshot));
    }
}

fn handle_send() {
    let (draft, already_sending) = {
        let st = state_lock();
        (st.draft_text.clone(), st.is_sending)
    };

    if already_sending {
        return;
    }

    if draft.is_empty() {
        {
            let mut st = state_lock();
            st.status_text = "Ошибка: поле текста пустое".to_string();
            st.status_color = "#f59e0b".to_string();
        }
        render_active_views();
        return;
    }

    if !refresh_connected_device() {
        {
            let mut st = state_lock();
            st.status_text = "Ошибка: нет подключённого Xiaomi Smart Band 10 в AstroBox".to_string();
            st.status_color = "#f87171".to_string();
        }
        render_active_views();
        return;
    }

    cancel_pending_timer();

    let (addr, device_name, bundle) = {
        let mut st = state_lock();
        st.msg_counter = st.msg_counter.saturating_add(1);
        let bundle = build_chunk_frames(&draft, st.msg_counter, MAX_FRAME_BYTES);
        st.is_sending = true;
        st.last_msg_id = bundle.msg_id.clone();
        st.last_utf8_bytes = bundle.utf8_bytes;
        st.last_chunk_count = bundle.frames.len();
        st.status_text = format!(
            "Открываю QuickNote и отправляю {} байт UTF-8 ({} пакет.)...",
            bundle.utf8_bytes,
            bundle.frames.len()
        );
        st.status_color = "#60a5fa".to_string();
        (st.device_addr.clone(), st.device_name.clone(), bundle)
    };
    render_active_views();

    // Auto-launch QuickNote on Band 10 so user does not have to open it manually first.
    launch_watch_app(&addr);

    // Send immediately (instant when app is already open) and arm a retry timer in case
    // Band 10 is cold-starting QuickNote (~1-2s before interconnect.onmessage is bound).
    let failed_at = send_frames(&addr, &bundle.frames);

    let timer_id = wit_bindgen::block_on(
        timer::set_timeout(RETRY_DELAY_FIRST_MS, &bundle.msg_id).into_future(),
    );

    {
        let mut st = state_lock();
        st.is_sending = false;
        st.pending = Some(PendingDelivery {
            msg_id: bundle.msg_id.clone(),
            addr: addr.clone(),
            device_name: device_name.clone(),
            frames: bundle.frames.clone(),
            utf8_bytes: bundle.utf8_bytes,
            wire_bytes: bundle.wire_bytes,
            retries_left: 2,
            timer_id: Some(timer_id),
        });

        if failed_at.is_some() {
            st.status_text = format!(
                "Запускаю QuickNote на {}, повторная отправка через 1.5 сек...",
                device_name
            );
            st.status_color = "#60a5fa".to_string();
        } else {
            st.status_text = format!(
                "Отправлено: {} байт UTF-8 ({} байт в {} пакет.) → {} (жду ACK...)",
                bundle.utf8_bytes,
                bundle.wire_bytes,
                bundle.frames.len(),
                device_name
            );
            st.status_color = "#34d399".to_string();
        }
    }
    render_active_views();
}

fn handle_timer_event(event_payload: &str) {
    let target_msg_id = serde_json::from_str::<serde_json::Value>(event_payload)
        .ok()
        .and_then(|v| v.get("payload").and_then(|p| p.as_str()).map(str::to_string))
        .unwrap_or_else(|| event_payload.to_string());

    let pending_opt = {
        let mut st = state_lock();
        match st.pending.as_mut() {
            Some(p) if p.msg_id == target_msg_id && p.retries_left > 0 => {
                p.retries_left -= 1;
                p.timer_id = None;
                Some(p.clone())
            }
            _ => None,
        }
    };

    let Some(pending) = pending_opt else {
        return;
    };

    let failed_at = send_frames(&pending.addr, &pending.frames);

    if pending.retries_left > 0 {
        let next_tid = wit_bindgen::block_on(
            timer::set_timeout(RETRY_DELAY_SECOND_MS, &pending.msg_id).into_future(),
        );
        let mut st = state_lock();
        if let Some(p) = st.pending.as_mut() {
            if p.msg_id == pending.msg_id {
                p.timer_id = Some(next_tid);
            }
        }
    } else {
        let mut st = state_lock();
        if st.pending.as_ref().map(|p| p.msg_id.as_str()) == Some(pending.msg_id.as_str()) {
            st.pending = None;
            if let Some(idx) = failed_at {
                st.status_text = format!(
                    "Ошибка отправки (пакет {}/{}). Откройте QuickNote на часах и повторите.",
                    idx,
                    pending.frames.len()
                );
                st.status_color = "#f87171".to_string();
            } else {
                st.status_text = format!(
                    "Отправлено: {} байт UTF-8 ({} байт в {} пакет.) → {}",
                    pending.utf8_bytes,
                    pending.wire_bytes,
                    pending.frames.len(),
                    pending.device_name
                );
                st.status_color = "#34d399".to_string();
            }
        }
        drop(st);
        render_active_views();
    }
}

fn handle_clear() {
    cancel_pending_timer();

    let clear_id = {
        let mut st = state_lock();
        if st.is_sending {
            return;
        }
        st.draft_text.clear();
        st.last_msg_id.clear();
        st.msg_counter = st.msg_counter.saturating_add(1);
        format!("clr-{}", st.msg_counter)
    };

    if refresh_connected_device() {
        let addr = state_lock().device_addr.clone();
        let payload = serde_json::to_string(&ClearFrame {
            cmd: "clear",
            id: &clear_id,
        })
        .unwrap_or_default();

        let ok = wit_bindgen::block_on(
            interconnect::send_qaic_message(&addr, TARGET_PACKAGE, &payload).into_future(),
        )
        .is_ok();

        let mut st = state_lock();
        if ok {
            st.status_text = "Поле и экран часов очищены".to_string();
        } else {
            st.status_text = "Поле ввода очищено".to_string();
        }
        st.status_color = "#9ca3af".to_string();
    } else {
        let mut st = state_lock();
        st.status_text = "Поле ввода очищено".to_string();
        st.status_color = "#9ca3af".to_string();
    }

    render_active_views();
}

fn handle_refresh() {
    if refresh_connected_device() {
        let mut st = state_lock();
        st.status_text = format!("Подключено: {}", st.device_name);
        st.status_color = "#34d399".to_string();
    } else {
        let mut st = state_lock();
        st.status_text = "Подключённые устройства не найдены".to_string();
        st.status_color = "#f87171".to_string();
    }
    render_active_views();
}

fn handle_interconnect_reply(payload: &str) {
    let Ok(outer) = serde_json::from_str::<serde_json::Value>(payload) else {
        return;
    };

    let inner_text = outer
        .get("payloadText")
        .and_then(|v| v.as_str())
        .or_else(|| outer.get("payload").and_then(|v| v.as_str()))
        .or_else(|| outer.get("data").and_then(|v| v.as_str()));

    let inner = if let Some(s) = inner_text {
        serde_json::from_str::<serde_json::Value>(s).unwrap_or(outer)
    } else {
        outer
    };

    if inner.get("ack").and_then(|v| v.as_bool()) != Some(true) {
        return;
    }

    let status = inner.get("status").and_then(|v| v.as_str()).unwrap_or("");
    let ack_id = inner.get("id").and_then(|v| v.as_str()).unwrap_or("");

    let timer_to_clear = {
        let mut st = state_lock();
        let tid = if st.pending.as_ref().map(|p| p.msg_id.as_str()) == Some(ack_id) {
            st.pending.take().and_then(|p| p.timer_id)
        } else {
            None
        };

        if status == "cleared" {
            st.status_text = "Экран часов очищен ✓".to_string();
        } else if !st.last_msg_id.is_empty() && ack_id == st.last_msg_id {
            st.status_text = format!(
                "Доставлено на часы ✓ ({} байт UTF-8, {} пакет.)",
                st.last_utf8_bytes, st.last_chunk_count
            );
        } else {
            st.status_text = "Подтверждение получено от часов ✓".to_string();
        }
        st.status_color = "#34d399".to_string();
        tid
    };

    if let Some(tid) = timer_to_clear {
        let _ = wit_bindgen::block_on(timer::clear_timer(tid).into_future());
    }
    render_active_views();
}

fn immediate_string(value: String) -> FutureReader<String> {
    let (writer, reader) = wit_future::new(String::new);
    wit_bindgen::spawn(async move {
        let _ = writer.write(value).await;
    });
    reader
}

fn immediate_unit() -> FutureReader<()> {
    let (writer, reader) = wit_future::new::<()>(|| ());
    wit_bindgen::spawn(async move {
        let _ = writer.write(()).await;
    });
    reader
}

struct QuickNotePlugin;

impl lifecycle::Guest for QuickNotePlugin {
    fn on_load() {}
}

impl event_v3::Guest for QuickNotePlugin {
    fn on_event(event_type: EventType, event_payload: String) -> FutureReader<String> {
        match event_type {
            EventType::InterconnectMessage => {
                handle_interconnect_reply(&event_payload);
            }
            EventType::Timer => {
                handle_timer_event(&event_payload);
            }
            EventType::DeviceAction => {
                let _ = refresh_connected_device();
                render_active_views();
            }
            _ => {}
        }
        immediate_string(String::new())
    }

    fn on_ui_event_v3(
        event_id: String,
        event: UiEvent,
        event_payload: String,
    ) -> FutureReader<String> {
        match (event_id.as_str(), event) {
            (EV_INPUT, UiEvent::Input | UiEvent::Change) => {
                // Only update state in memory — do NOT re-render, otherwise iOS drops focus
                // and dismisses the keyboard after every keystroke.
                let parsed = extract_input_payload(&event_payload);
                state_lock().draft_text = parsed;
            }
            (EV_SEND, UiEvent::Click) => {
                handle_send();
            }
            (EV_CLEAR, UiEvent::Click) => {
                handle_clear();
            }
            (EV_REFRESH, UiEvent::Click) => {
                handle_refresh();
            }
            _ => {}
        }
        immediate_string(String::new())
    }

    fn on_ui_render(element_id: String) -> FutureReader<()> {
        let _ = refresh_connected_device();
        let snapshot = {
            let mut st = state_lock();
            st.active_ui_id = Some(element_id.clone());
            st.clone()
        };
        ui_v3::render(&element_id, build_main_ui(&snapshot));
        immediate_unit()
    }

    fn on_card_render(card_id: String) -> FutureReader<()> {
        let _ = refresh_connected_device();
        let snapshot = {
            let mut st = state_lock();
            st.active_card_id = Some(card_id.clone());
            st.clone()
        };
        ui_v3::render(&card_id, build_quick_card(&snapshot));
        immediate_unit()
    }
}

export!(QuickNotePlugin);
