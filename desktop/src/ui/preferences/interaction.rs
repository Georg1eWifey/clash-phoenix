//! Keyboard and search behavior shared by the editors shown in a settings dialog.

use std::{cell::Cell, rc::Rc};

use gpui::{
    App, BorderStyle, BoxShadow, Div, Global, InteractiveElement, KeyDownEvent, ParentElement as _, ScrollHandle,
    Stateful, Styled as _, canvas, point, px, quad, transparent_black,
};
use gpui_component::{ActiveTheme as _, input::Enter};

/// The row a settings search opened the current dialog for.
struct Target {
    title: String,
    /// The setting shown in its place while it keeps the row hidden.
    fallback: Option<String>,
    scroll: ScrollHandle,
    found: Cell<bool>,
    /// 1 once the fallback was scrolled to, 2 once the row itself was.
    revealed: Cell<u8>,
}

#[derive(Default)]
struct Current(Option<Rc<Target>>);

impl Global for Current {}

pub(in crate::ui) fn locate(title: String, fallback: Option<String>, scroll: &ScrollHandle, cx: &mut App) {
    cx.set_global(Current(Some(Rc::new(Target {
        title,
        fallback,
        scroll: scroll.clone(),
        found: Cell::default(),
        revealed: Cell::default(),
    }))));
}

pub(in crate::ui) fn forget_located(cx: &mut App) {
    cx.set_global(Current::default());
}

fn target(cx: &App) -> Option<&Rc<Target>> {
    cx.try_global::<Current>()?.0.as_ref()
}

/// Call before building the rows of a frame, so `mark` can tell whether the row is shown.
pub(in crate::ui) fn begin_rows(cx: &App) {
    if let Some(target) = target(cx) {
        target.found.set(false);
    }
}

/// Outline the row labelled `label` and scroll to it when a settings search leads there.
pub(in crate::ui) fn mark(row: Div, label: &str, cx: &App) -> Div {
    let Some(target) = target(cx) else {
        return row;
    };
    // A heading can repeat the label of its first row; the first one wins.
    let exact = target.title == label && !target.found.replace(true);
    if !exact && target.fallback.as_deref() != Some(label) {
        return row;
    }
    let target = Rc::clone(target);
    let accent = cx.theme().primary;
    row.relative().child(
        canvas(
            move |bounds, window, _| {
                let shown = exact || !target.found.get();
                let level = 1 + u8::from(exact);
                if shown && target.revealed.get() < level {
                    target.revealed.set(level);
                    let scroll = target.scroll.clone();
                    window.on_next_frame(move |window, _| {
                        let offset = scroll.offset().y + scroll.bounds().center().y - bounds.center().y;
                        scroll.set_offset(point(px(0.), offset.min(px(0.))));
                        window.refresh();
                    });
                }
                shown
            },
            move |bounds, shown, window, _| {
                if shown {
                    window.paint_quad(quad(
                        bounds.dilate(px(3.)),
                        px(6.),
                        transparent_black(),
                        px(2.),
                        accent,
                        BorderStyle::Solid,
                    ));
                }
            },
        )
        .absolute()
        .inset_0(),
    )
}

/// Keep Enter on the focused control. A dialog treats an Enter nobody claims as confirmation,
/// which would close it and leave the edit unsaved.
pub(in crate::ui) fn claim_enter<E: InteractiveElement>(root: E) -> E {
    root.on_action(|_: &Enter, _, _| {})
        .on_key_down(|event: &KeyDownEvent, window, _| {
            if event.keystroke.key == "enter" {
                window.prevent_default();
            }
        })
}

/// Keyboard focus outline for a custom switch, which draws none itself.
pub(in crate::ui) fn focus_ring(switch: Stateful<Div>, cx: &App) -> Stateful<Div> {
    let ring = cx.theme().ring;
    switch.focus_visible(move |style| {
        style.shadow(vec![BoxShadow {
            color: ring,
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius: px(2.),
            inset: false,
        }])
    })
}
