//! The form behind a network editor: the values being edited, the ones they were loaded from and
//! the inputs that show them. A refresh updates only the members that were not edited.

use gpui::{
    App, AppContext as _, Context, Div, Entity, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window, div, px,
};
use gpui_component::{
    Disableable as _, Sizable as _,
    input::{Editor, EditorState, Input, InputEvent, InputState, Textarea, TextareaState},
    switch::Switch,
};

use super::{
    NetworkSettings, Snapshot,
    widgets::{divider, field_block, segments, setting},
};
use crate::ui::{
    kit,
    locale::{t, tr_dynamic},
};

/// Values whose members are edited one by one.
pub(super) trait Follow {
    /// Take the members of `next` that still read as they were `saved`.
    fn follow(&mut self, saved: &Self, next: &Self);
}

macro_rules! follow {
    ($($name:ident { $($field:ident),* $(,)? })*) => {$(
        impl $crate::ui::network_settings::form::Follow for $name {
            fn follow(&mut self, saved: &Self, next: &Self) {
                // Naming every field makes a forgotten one a compile error.
                let Self { $($field),* } = next;
                $(self.$field.follow(&saved.$field, $field);)*
            }
        }
    )*};
}
pub(super) use follow;

macro_rules! follow_whole {
    ($([$($item:ident)?] $name:ty),*) => {$(
        impl $(<$item: Clone + PartialEq>)? Follow for $name {
            fn follow(&mut self, saved: &Self, next: &Self) {
                if self == saved {
                    self.clone_from(next);
                }
            }
        }
    )*};
}
follow_whole!([] bool, [] String, [T] Vec<T>);

impl<T: Follow, const N: usize> Follow for [T; N] {
    fn follow(&mut self, saved: &Self, next: &Self) {
        for ((value, saved), next) in self.iter_mut().zip(saved).zip(next) {
            value.follow(saved, next);
        }
    }
}

/// What an editor with a save bar works on.
pub(super) trait Editable: Follow + Clone + PartialEq + 'static {
    fn load(snap: &Snapshot) -> Self;

    /// Why the values cannot be saved.
    fn invalid(&self, _saved: &Self) -> Option<SharedString> {
        None
    }

    /// Write the edited values. The save bar has checked them and that nothing else is being written.
    fn save(view: &mut NetworkSettings, cx: &mut Context<NetworkSettings>);
}

/// State of an open editor, shown in the save bar below it.
pub(super) struct SaveState {
    pub(super) id: &'static str,
    pub(super) dirty: bool,
    pub(super) busy: bool,
    pub(super) error: Option<SharedString>,
    pub(super) save: fn(&mut NetworkSettings, &mut Context<NetworkSettings>),
}

/// What the save bar and a refresh need from any editor.
pub(super) trait SaveForm {
    fn load(&mut self, snap: &Snapshot);
    fn save_state(&self) -> SaveState;
    fn discard(&mut self);
}

impl<T: Editable> SaveForm for SectionForm<T> {
    fn load(&mut self, snap: &Snapshot) {
        self.sync(&T::load(snap));
    }

    fn save_state(&self) -> SaveState {
        SaveState {
            id: self.id,
            dirty: self.dirty(),
            busy: self.busy(),
            error: self.value.invalid(&self.saved),
            save: T::save,
        }
    }

    fn discard(&mut self) {
        self.show(self.saved.clone());
    }
}

macro_rules! text_inputs {
    ($($(#[$meta:meta])* $variant:ident($state:ty)),*) => {
        #[derive(Clone)]
        pub(super) enum TextInput { $($(#[$meta])* $variant(Entity<$state>)),* }

        impl TextInput {
            fn text(&self, cx: &App) -> SharedString {
                match self { $(Self::$variant(input) => input.read(cx).value()),* }
            }

            fn put(&self, text: String, window: &mut Window, cx: &mut App) {
                match self {
                    $(Self::$variant(input) => input.update(cx, |state, cx| state.set_value(text, window, cx))),*
                }
            }

            fn watch(
                &self,
                cx: &mut Context<NetworkSettings>,
                on_event: impl Fn(&mut NetworkSettings, &InputEvent, &mut Context<NetworkSettings>) + 'static,
            ) {
                match self {
                    $(Self::$variant(input) => {
                        cx.subscribe(input, move |view, _, event: &InputEvent, cx| on_event(view, event, cx)).detach();
                    })*
                }
            }
        }
    };
}
text_inputs!(
    Line(InputState),
    Secret(InputState),
    Area(TextareaState),
    Code(EditorState)
);

impl TextInput {
    const fn single_line(&self) -> bool {
        matches!(self, Self::Line(_) | Self::Secret(_))
    }

    /// `size` is the width of a line and the height of anything taller.
    pub(super) fn sized(&self, size: f32, disabled: bool) -> Div {
        let size = px(size);
        match self {
            Self::Line(input) => div()
                .w(size)
                .max_w_full()
                .child(Input::new(input).small().disabled(disabled)),
            Self::Secret(input) => div()
                .w(size)
                .max_w_full()
                .child(Input::new(input).small().mask_toggle().disabled(disabled)),
            Self::Area(input) => div().child(Textarea::new(input).small().h(size).disabled(disabled)),
            Self::Code(input) => div().child(Editor::new(input).small().h(size).disabled(disabled)),
        }
    }

    /// A line that takes the space its row has left.
    pub(super) fn fill(&self, disabled: bool) -> Div {
        self.sized(0., disabled).flex_1().min_w(px(128.))
    }
}

type Slot<T> = Box<dyn Fn(&mut T) -> &mut String>;

/// An input and the member of the values it edits.
struct Binding<T> {
    input: TextInput,
    slot: Slot<T>,
    /// Spaces around the text are not part of the value.
    trims: bool,
    /// The member was changed by something else than typing. Inputs are written with the next frame.
    stale: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Label {
    Key(&'static str),
    Text(&'static str),
}

impl Label {
    fn show(self) -> SharedString {
        match self {
            Self::Key(key) => tr_dynamic(key),
            Self::Text(text) => text.into(),
        }
    }
}

pub(super) enum Control<T: 'static> {
    Switch(fn(&T) -> bool, fn(&mut T, bool)),
    /// Stored values with their names.
    Choice(&'static [(&'static str, &'static str)], fn(&mut T) -> &mut String),
    /// Width, placeholder and member of a single-line input.
    Line(f32, &'static str, fn(&mut T) -> &mut String),
    /// Height, placeholder and member of a multi-line input below its label.
    Area(f32, &'static str, fn(&mut T) -> &mut String),
    Heading,
    Divider,
}

/// One declared line of a form.
pub(super) struct Row<T: 'static> {
    label: Label,
    hint: Option<Label>,
    control: Control<T>,
    needs: Option<fn(&T) -> bool>,
}

impl<T> Row<T> {
    pub(super) const DIVIDER: Self = Self::new(Label::Text(""), Control::Divider);

    pub(super) const fn new(label: Label, control: Control<T>) -> Self {
        Self {
            label,
            hint: None,
            control,
            needs: None,
        }
    }

    pub(super) const fn hint(mut self, hint: Label) -> Self {
        self.hint = Some(hint);
        self
    }

    /// Disable the control unless the values allow it.
    pub(super) const fn needs(mut self, needs: fn(&T) -> bool) -> Self {
        self.needs = Some(needs);
        self
    }
}

pub(super) struct SectionForm<T: 'static> {
    id: &'static str,
    value: T,
    saved: T,
    bindings: Vec<Binding<T>>,
    rows: Vec<(&'static Row<T>, Option<TextInput>)>,
    owner: fn(&mut NetworkSettings) -> &mut Self,
    job: kit::AsyncJob,
}

impl<T: Follow + Clone + PartialEq + 'static> SectionForm<T> {
    pub(super) fn new(id: &'static str, value: T, owner: fn(&mut NetworkSettings) -> &mut Self) -> Self {
        Self {
            id,
            saved: value.clone(),
            value,
            bindings: Vec::new(),
            rows: Vec::new(),
            owner,
            job: kit::AsyncJob::default(),
        }
    }

    // MARK: Values

    pub(super) const fn value(&self) -> &T {
        &self.value
    }

    pub(super) const fn saved(&self) -> &T {
        &self.saved
    }

    pub(super) fn dirty(&self) -> bool {
        self.value != self.saved
    }

    pub(super) fn busy(&self) -> bool {
        self.job.busy()
    }

    /// Adopt newly read values; edited members are kept.
    pub(super) fn sync(&mut self, next: &T) {
        let saved = std::mem::replace(&mut self.saved, next.clone());
        self.edit(|value| value.follow(&saved, next));
    }

    /// Change the values from code and show the result.
    pub(super) fn edit(&mut self, change: impl FnOnce(&mut T)) {
        let mut before = self.value.clone();
        change(&mut self.value);
        for binding in &mut self.bindings {
            binding.stale |= (binding.slot)(&mut self.value) != (binding.slot)(&mut before);
        }
    }

    /// Show other values without touching the saved ones, replacing text that merely reads the same.
    pub(super) fn show(&mut self, value: T) {
        self.value = value;
        for binding in &mut self.bindings {
            binding.stale = true;
        }
    }

    /// The values were saved, so a later edit back to the old ones is a change again.
    pub(super) fn commit(&mut self) {
        self.saved = self.value.clone();
    }

    // MARK: Inputs

    /// Input writes need a window, which only render provides.
    pub(super) fn flush(&mut self, window: &mut Window, cx: &mut App) {
        for binding in self.bindings.iter_mut().filter(|binding| binding.stale) {
            binding.stale = false;
            let text = (binding.slot)(&mut self.value);
            if binding.input.text(cx).as_ref() != text.as_str() {
                binding.input.put(text.clone(), window, cx);
            }
        }
    }

    fn read(&mut self, index: usize, cx: &App) {
        let binding = &mut self.bindings[index];
        // A value set from code meanwhile replaces what was typed.
        if !binding.stale {
            let text = binding.input.text(cx);
            let text = if binding.trims { text.trim() } else { text.as_ref() };
            text.clone_into((binding.slot)(&mut self.value));
        }
    }

    fn bind(
        &mut self,
        input: TextInput,
        submits: bool,
        slot: impl Fn(&mut T) -> &mut String + 'static,
        cx: &mut Context<NetworkSettings>,
    ) -> TextInput {
        let (owner, index, single_line) = (self.owner, self.bindings.len(), input.single_line());
        input.watch(cx, move |view, event, cx| match event {
            InputEvent::Change => {
                owner(view).read(index, cx);
                cx.notify();
            }
            // Plain Enter starts a new line in taller inputs.
            InputEvent::PressEnter { secondary, .. } if submits && (single_line || *secondary) => view.submit(cx),
            _ => {}
        });
        self.bindings.push(Binding {
            input: input.clone(),
            slot: Box::new(slot),
            trims: single_line,
            stale: true,
        });
        input
    }

    pub(super) fn line(
        &mut self,
        placeholder: impl Into<SharedString>,
        slot: impl Fn(&mut T) -> &mut String + 'static,
        window: &mut Window,
        cx: &mut Context<NetworkSettings>,
    ) -> TextInput {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        self.bind(TextInput::Line(input), true, slot, cx)
    }

    /// A line whose surrounding spaces belong to the text.
    pub(super) fn exact_line(
        &mut self,
        placeholder: impl Into<SharedString>,
        slot: impl Fn(&mut T) -> &mut String + 'static,
        window: &mut Window,
        cx: &mut Context<NetworkSettings>,
    ) -> TextInput {
        let input = self.line(placeholder, slot, window, cx);
        if let Some(binding) = self.bindings.last_mut() {
            binding.trims = false;
        }
        input
    }

    /// A line that only narrows a list, so Enter submits nothing.
    pub(super) fn filter(
        &mut self,
        placeholder: impl Into<SharedString>,
        slot: impl Fn(&mut T) -> &mut String + 'static,
        window: &mut Window,
        cx: &mut Context<NetworkSettings>,
    ) -> TextInput {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        self.bind(TextInput::Line(input), false, slot, cx)
    }

    pub(super) fn secret(
        &mut self,
        slot: impl Fn(&mut T) -> &mut String + 'static,
        window: &mut Window,
        cx: &mut Context<NetworkSettings>,
    ) -> TextInput {
        let input = cx.new(|cx| InputState::new(window, cx).masked(true));
        self.bind(TextInput::Secret(input), true, slot, cx)
    }

    pub(super) fn area(
        &mut self,
        placeholder: impl Into<SharedString>,
        rows: usize,
        slot: impl Fn(&mut T) -> &mut String + 'static,
        window: &mut Window,
        cx: &mut Context<NetworkSettings>,
    ) -> TextInput {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .rows(rows)
                .soft_wrap(true)
        });
        self.bind(TextInput::Area(input), true, slot, cx)
    }

    pub(super) fn code(
        &mut self,
        language: &'static str,
        slot: impl Fn(&mut T) -> &mut String + 'static,
        window: &mut Window,
        cx: &mut Context<NetworkSettings>,
    ) -> TextInput {
        let input = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language)
                .line_number(true)
                .soft_wrap(true)
        });
        self.bind(TextInput::Code(input), true, slot, cx)
    }

    /// Create the inputs of declared rows, which `rows` then shows.
    pub(super) fn with_rows(
        mut self,
        rows: &'static [Row<T>],
        window: &mut Window,
        cx: &mut Context<NetworkSettings>,
    ) -> Self {
        for row in rows {
            let input = match row.control {
                Control::Line(_, placeholder, slot) => Some(self.line(placeholder, slot, window, cx)),
                Control::Area(_, placeholder, slot) => Some(self.area(placeholder, 2, slot, window, cx)),
                _ => None,
            };
            self.rows.push((row, input));
        }
        self
    }

    // MARK: Views

    pub(super) fn rows(&self, cx: &Context<NetworkSettings>) -> Vec<Div> {
        self.rows
            .iter()
            .enumerate()
            .map(|(index, (row, input))| self.row(index, row, input.as_ref(), cx))
            .collect()
    }

    fn row(&self, index: usize, row: &Row<T>, input: Option<&TextInput>, cx: &Context<NetworkSettings>) -> Div {
        let (label, hint) = (row.label.show(), row.hint.map(Label::show));
        let disabled = self.busy() || row.needs.is_some_and(|needs| !needs(&self.value));
        let control = match row.control {
            Control::Divider => return divider(cx),
            Control::Heading => return kit::heading(label),
            Control::Area(height, ..) => {
                let input = div().children(input.map(|input| input.sized(height, disabled)));
                return field_block(label, hint, input, cx);
            }
            Control::Line(width, ..) => div()
                .children(input.map(|input| input.sized(width, disabled)))
                .into_any_element(),
            Control::Switch(get, set) => {
                let id = SharedString::from(format!("{}-{index}", self.id));
                self.switch(id, get(&self.value), disabled, set, cx).into_any_element()
            }
            Control::Choice(options, slot) => {
                let owner = self.owner;
                let mut value = self.value.clone();
                let current = slot(&mut value).as_str();
                segments(
                    &format!("{}-{index}", self.id),
                    options
                        .iter()
                        .map(|&(value, name)| (value, name.into(), value == current, disabled)),
                    move |view, value, _| owner(view).edit(|values| (*value).clone_into(slot(values))),
                    cx,
                )
                .into_any_element()
            }
        };
        setting(label, hint, control, cx)
    }

    /// A switch bound to a member of the values.
    pub(super) fn switch(
        &self,
        id: impl Into<gpui::ElementId>,
        on: bool,
        disabled: bool,
        set: impl Fn(&mut T, bool) + 'static,
        cx: &Context<NetworkSettings>,
    ) -> Switch {
        let owner = self.owner;
        Switch::new(id)
            .checked(on)
            .disabled(disabled || self.busy())
            .on_click(cx.listener(move |view, on: &bool, _, cx| {
                owner(view).edit(|values| set(values, *on));
                cx.notify();
            }))
    }

    // MARK: Saving

    /// Write the values and hand the result to `done`. A reload follows either way.
    pub(super) fn write<R: Send + 'static>(
        &self,
        work: impl Future<Output = anyhow::Result<R>> + Send + 'static,
        done: impl FnOnce(&mut NetworkSettings, anyhow::Result<R>, &mut Context<NetworkSettings>) + 'static,
        cx: &mut Context<NetworkSettings>,
    ) {
        self.job.start(cx, work, move |view, result, cx| {
            done(view, result, cx);
            view.refresh(cx);
        });
    }

    /// Write the values, then show `stored`, which is what a reload is going to read.
    pub(super) fn write_as(
        &self,
        stored: T,
        work: impl Future<Output = anyhow::Result<()>> + Send + 'static,
        cx: &mut Context<NetworkSettings>,
    ) {
        let owner = self.owner;
        self.write(
            work,
            move |view, result, _| match result {
                Ok(()) => {
                    owner(view).show(stored);
                    kit::notice(t!("shared.feedback.notifications.common.saveSuccess"));
                }
                Err(err) => kit::error(err),
            },
            cx,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Default, PartialEq)]
    struct Values {
        name: String,
        on: bool,
        list: Vec<u8>,
    }
    follow!(Values { name, on, list });

    fn values(name: &str, on: bool, list: &[u8]) -> Values {
        Values {
            name: name.to_owned(),
            on,
            list: list.to_vec(),
        }
    }

    fn form(saved: Values) -> SectionForm<Values> {
        // The owner is only asked for once something is clicked or written.
        #[allow(clippy::unimplemented)]
        SectionForm::new("test", saved, |_| unimplemented!())
    }

    #[test]
    fn a_refresh_keeps_edited_members_and_updates_the_others() {
        let mut form = form(values("a", false, &[1]));
        assert!(!form.dirty());
        form.edit(|values| values.name = "mine".to_owned());
        assert!(form.dirty());

        form.sync(&values("b", true, &[1, 2]));
        assert_eq!(form.value(), &values("mine", true, &[1, 2]));
        assert_eq!(form.saved(), &values("b", true, &[1, 2]));
        // The edit is all that is left to save, and taking it back leaves nothing.
        form.edit(|values| values.name = "b".to_owned());
        assert!(!form.dirty());
    }

    #[test]
    fn a_refresh_that_brings_the_edited_value_settles_it() {
        let mut form = form(values("a", false, &[]));
        form.edit(|values| values.name = "b".to_owned());
        form.sync(&values("b", false, &[]));
        assert!(!form.dirty());
        form.sync(&values("c", false, &[]));
        assert_eq!(form.value().name, "c");
    }

    #[test]
    fn discarding_returns_to_the_latest_saved_values() {
        let mut form = form(values("a", false, &[1]));
        form.edit(|values| *values = Values::default());
        form.sync(&values("b", true, &[2]));
        assert!(form.dirty());
        let saved = form.saved().clone();
        form.show(saved);
        assert!(!form.dirty());
        assert_eq!(form.value(), &values("b", true, &[2]));
    }

    #[test]
    fn saved_values_stay_edited_until_a_reload_confirms_them() {
        let mut form = form(values("a", false, &[]));
        form.edit(|values| values.name = " b ".to_owned());
        // The write normalized the text, and a reload that reads something else must not hide it.
        form.show(values("b", false, &[]));
        form.sync(&values("a", false, &[]));
        assert!(form.dirty());
        assert_eq!(form.value().name, "b");
        form.sync(&values("b", false, &[]));
        assert!(!form.dirty());
    }

    #[test]
    fn committing_makes_the_old_value_an_edit_again() {
        let mut form = form(values("a", false, &[]));
        form.edit(|values| values.on = true);
        form.commit();
        assert!(!form.dirty());
        form.edit(|values| values.on = false);
        form.sync(&values("a", true, &[]));
        assert!(form.dirty());
        assert!(!form.value().on);
    }

    #[test]
    fn array_members_follow_one_by_one() {
        let mut current = ["a".to_owned(), "edited".to_owned()];
        current.follow(&["a".to_owned(), "b".to_owned()], &["x".to_owned(), "y".to_owned()]);
        assert_eq!(current, ["x", "edited"]);
    }
}
