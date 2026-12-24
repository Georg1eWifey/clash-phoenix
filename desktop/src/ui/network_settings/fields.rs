//! Draft primitives: a draft survives an async refresh once edited, and follows it otherwise.

use std::{cell::RefCell, rc::Rc};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, SharedString, Window};
use gpui_component::input::{EditorState, InputEvent, InputState, TextareaState};

use super::NetworkSettings;

type Job = Box<dyn FnOnce(&mut Window, &mut App)>;

/// Input writes need a window, which only render provides; they wait here until then.
#[derive(Clone, Default)]
pub(super) struct Queue(Rc<RefCell<Vec<Job>>>);

impl Queue {
    pub(super) fn flush(&self, window: &mut Window, cx: &mut App) {
        let jobs = std::mem::take(&mut *self.0.borrow_mut());
        for job in jobs {
            job(window, cx);
        }
    }
}

pub(super) trait TextState: EventEmitter<InputEvent> + Sized + 'static {
    /// Plain Enter submits instead of starting a new line.
    const SINGLE_LINE: bool;
    fn text(&self) -> SharedString;
    fn put(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>);
}

macro_rules! text_state {
    ($($state:ty: $single_line:literal),*) => {$(
        impl TextState for $state {
            const SINGLE_LINE: bool = $single_line;
            fn text(&self) -> SharedString { self.value() }
            fn put(&mut self, value: String, window: &mut Window, cx: &mut Context<Self>) {
                self.set_value(value, window, cx);
            }
        }
    )*};
}
text_state!(InputState: true, TextareaState: false, EditorState: false);

/// A text input with the persisted value it was loaded from.
pub(super) struct Field<S: TextState = InputState> {
    pub(super) input: Entity<S>,
    base: String,
    pending: Rc<RefCell<Option<String>>>,
    queue: Queue,
}

impl<S: TextState> Field<S> {
    fn wrap(input: Entity<S>, queue: &Queue, cx: &mut Context<NetworkSettings>) -> Self {
        cx.subscribe(&input, |view, _, event: &InputEvent, cx| match event {
            InputEvent::PressEnter { secondary, .. } if S::SINGLE_LINE || *secondary => view.submit(cx),
            _ => {}
        })
        .detach();
        Self::wrap_filter(input, queue, cx)
    }

    /// For text that is not part of what the section submits.
    fn wrap_filter(input: Entity<S>, queue: &Queue, cx: &mut Context<NetworkSettings>) -> Self {
        cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            input,
            base: String::new(),
            pending: Rc::default(),
            queue: queue.clone(),
        }
    }

    pub(super) fn value(&self, cx: &App) -> String {
        self.pending
            .borrow()
            .clone()
            .unwrap_or_else(|| self.input.read(cx).text().to_string())
    }

    pub(super) fn trimmed(&self, cx: &App) -> String {
        self.value(cx).trim().to_owned()
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.value(cx) != self.base
    }

    pub(super) fn set(&self, value: impl Into<String>, cx: &App) {
        let value = value.into();
        if self.value(cx) == value {
            return;
        }
        // The queued write consumes the latest value. Multiple reloads before
        // the next render must not accumulate callbacks for the same input.
        if self.pending.replace(Some(value)).is_some() {
            return;
        }
        let (input, pending) = (self.input.clone(), Rc::clone(&self.pending));
        self.queue.0.borrow_mut().push(Box::new(move |window, cx| {
            if let Some(value) = pending.borrow_mut().take() {
                input.update(cx, |state, cx| state.put(value, window, cx));
            }
        }));
    }

    /// Adopt a new persisted value; an edited draft is kept.
    pub(super) fn sync(&mut self, next: impl Into<String>, cx: &App) {
        let next = next.into();
        if !self.dirty(cx) {
            self.set(next.clone(), cx);
        }
        self.base = next;
    }

    pub(super) fn reset(&self, cx: &App) {
        self.set(self.base.clone(), cx);
    }

    pub(super) fn base(&self) -> &str {
        &self.base
    }
}

pub(super) fn input(queue: &Queue, placeholder: &str, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Field {
    let placeholder = placeholder.to_owned();
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    Field::wrap(input, queue, cx)
}

/// An input that only narrows a list.
pub(super) fn filter(
    queue: &Queue,
    placeholder: &str,
    window: &mut Window,
    cx: &mut Context<NetworkSettings>,
) -> Field {
    let placeholder = placeholder.to_owned();
    let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    Field::wrap_filter(input, queue, cx)
}

pub(super) fn secret(queue: &Queue, window: &mut Window, cx: &mut Context<NetworkSettings>) -> Field {
    let input = cx.new(|cx| InputState::new(window, cx).masked(true));
    Field::wrap(input, queue, cx)
}

pub(super) fn textarea(
    queue: &Queue,
    placeholder: &str,
    rows: usize,
    window: &mut Window,
    cx: &mut Context<NetworkSettings>,
) -> Field<TextareaState> {
    let placeholder = placeholder.to_owned();
    let input = cx.new(|cx| {
        TextareaState::new(window, cx)
            .placeholder(placeholder)
            .rows(rows)
            .soft_wrap(true)
    });
    Field::wrap(input, queue, cx)
}

pub(super) fn editor(
    queue: &Queue,
    language: &'static str,
    window: &mut Window,
    cx: &mut Context<NetworkSettings>,
) -> Field<EditorState> {
    let input = cx.new(|cx| {
        EditorState::new(window, cx)
            .language(language)
            .line_number(true)
            .soft_wrap(true)
    });
    Field::wrap(input, queue, cx)
}

/// A non-text control value with the persisted value it was loaded from.
#[derive(Clone, Default)]
pub(super) struct Draft<T> {
    pub(super) value: T,
    base: T,
}

impl<T: Clone + PartialEq> Draft<T> {
    pub(super) fn dirty(&self) -> bool {
        self.value != self.base
    }

    pub(super) fn sync(&mut self, next: T) {
        if !self.dirty() {
            self.value = next.clone();
        }
        self.base = next;
    }

    pub(super) fn reset(&mut self) {
        self.value = self.base.clone();
    }

    /// The value was saved, so a later edit back to the old one is a change again.
    pub(super) fn commit(&mut self) {
        self.base = self.value.clone();
    }
}
