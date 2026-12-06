//! Same-page browser API. Requests run on the UI thread so AI and human edits share history.
use js_sys::{Function, Promise};
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

struct Pending {
    json: String,
    resolve: Function,
    reject: Function,
}
thread_local! {
    static QUEUE: RefCell<Vec<Pending>> = const { RefCell::new(Vec::new()) };
    static CONTEXT: RefCell<Option<egui::Context>> = const { RefCell::new(None) };
}

/// `window.webcad.request({...})` wraps this export and parses the JSON response.
#[wasm_bindgen(js_name = webcadRequest)]
pub fn request(json: String) -> Promise {
    Promise::new(&mut |resolve, reject| {
        let ready = CONTEXT.with(|ctx| ctx.borrow().clone());
        let Some(ctx) = ready else {
            let _ = reject.call1(
                &JsValue::NULL,
                &JsValue::from_str("webcad is still loading"),
            );
            return;
        };
        QUEUE.with(|queue| {
            let mut queue = queue.borrow_mut();
            if queue.len() >= 128 || json.len() > 2 * 1024 * 1024 {
                let _ = reject.call1(
                    &JsValue::NULL,
                    &JsValue::from_str("automation request limit exceeded"),
                );
                return;
            }
            queue.push(Pending {
                json: json.clone(),
                resolve,
                reject,
            });
        });
        ctx.request_repaint();
    })
}

pub fn drain(ctx: &egui::Context, ed: &mut crate::editor::Editor) {
    CONTEXT.with(|stored| *stored.borrow_mut() = Some(ctx.clone()));
    let pending = QUEUE.with(|queue| std::mem::take(&mut *queue.borrow_mut()));
    for request in pending {
        match crate::automation::execute_json(ed, &request.json) {
            Ok(output) => {
                let _ = request
                    .resolve
                    .call1(&JsValue::NULL, &JsValue::from_str(&output));
            }
            Err(error) => {
                let _ = request
                    .reject
                    .call1(&JsValue::NULL, &JsValue::from_str(&error));
            }
        }
    }
}
