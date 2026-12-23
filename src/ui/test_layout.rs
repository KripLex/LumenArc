//! Optional geometry for the isolated Windows UI driver. The driver still
//! clicks the real window and verifies changes through the host.
use gpui::{prelude::*, *};
use std::{cell::RefCell, collections::BTreeMap, sync::OnceLock};

type Layout = BTreeMap<String, [f32; 4]>;
thread_local! {
    static CONTROLS: RefCell<Layout> = RefCell::default();
}

pub(super) fn enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| crate::sandbox() && crate::dir().join("capture-layout").is_file())
}

pub(super) fn mark(name: impl Into<String>) -> impl IntoElement {
    let name = name.into();
    canvas(
        move |b, _, _| {
            CONTROLS.with_borrow_mut(|controls| {
                // Use the first rendered instance for repeated labels (e.g. monitors).
                controls.entry(name).or_insert([
                    b.origin.x.into(),
                    b.origin.y.into(),
                    b.size.width.into(),
                    b.size.height.into(),
                ]);
            });
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub(super) fn frame() -> impl IntoElement {
    canvas(
        |_, _, _| CONTROLS.with_borrow_mut(Layout::clear),
        |_, _, _, _| {
            // All controls, including deferred popovers, have been laid out by paint.
            let dir = crate::dir();
            let tmp = dir.join("ui-layout.tmp");
            let data = CONTROLS
                .with_borrow(|controls| serde_json::to_vec(&(std::process::id(), controls)));
            if let Ok(bytes) = data
                && std::fs::write(&tmp, bytes).is_ok()
            {
                let _ = std::fs::rename(tmp, dir.join("ui-layout.json"));
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
