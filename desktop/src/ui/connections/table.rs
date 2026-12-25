use super::{Connections, Field, button, close_label};
use crate::ui::state::Preference;
use gpui::{
    App, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, px, svg,
};
use gpui_component::{
    ActiveTheme as _, Disableable as _,
    button::ButtonVariants as _,
    table::{Column, TableDelegate, TableEvent, TableState},
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const LAYOUT: Preference<Layout> = Preference::new("connections.columns");

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Layout {
    order: Vec<Field>,
    hidden: HashSet<Field>,
    widths: HashMap<Field, f32>,
    sort: Option<(Field, bool)>,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            order: Field::ALL.to_vec(),
            hidden: HashSet::new(),
            widths: HashMap::new(),
            sort: None,
        }
    }
}

impl Layout {
    fn reconcile(&mut self) {
        let mut used = HashSet::new();
        self.order.retain(|field| used.insert(*field));
        self.order
            .extend(Field::ALL.into_iter().filter(|field| !used.contains(field)));
        if self.hidden.len() == self.order.len() {
            self.hidden.remove(&Field::Host);
        }
        if self.sort.is_some_and(|(field, _)| self.hidden.contains(&field)) {
            self.sort = None;
        }
    }

    fn visible(&self) -> impl Iterator<Item = Field> + '_ {
        self.order.iter().copied().filter(|field| !self.hidden.contains(field))
    }

    /// A click goes to the useful direction first, then the opposite one, then the default order.
    /// Traffic starts with the largest value and text with A.
    fn cycle(&mut self, field: Field) {
        let first = field.traffic();
        self.sort = match self.sort {
            Some((key, down)) if key == field => (down == first).then_some((field, !first)),
            _ => Some((field, first)),
        };
    }

    fn reorder(&mut self, from: usize, to: usize) {
        let mut visible = self.visible();
        let Some(a) = visible.nth(from) else { return };
        let Some(b) = self.visible().nth(to) else { return };
        drop(visible);
        if let Some(from) = self.order.iter().position(|v| *v == a)
            && let Some(to) = self.order.iter().position(|v| *v == b)
        {
            self.order.remove(from);
            self.order.insert(to, a);
        }
    }
}

pub(super) struct Grid {
    owner: WeakEntity<Connections>,
    layout: Layout,
    fields: Vec<Field>,
    rows: usize,
    closed: bool,
}

impl Grid {
    pub(super) fn new(owner: WeakEntity<Connections>, cx: &App) -> Self {
        let mut layout = LAYOUT.get(cx).unwrap_or_default();
        layout.reconcile();
        let fields = layout.visible().collect();
        Self {
            owner,
            layout,
            fields,
            rows: 0,
            closed: false,
        }
    }

    pub(super) const fn sorting(&self) -> Option<(Field, bool)> {
        self.layout.sort
    }

    pub(super) fn choices(&self) -> impl Iterator<Item = (Field, bool)> + '_ {
        self.layout
            .order
            .iter()
            .map(|field| (*field, !self.layout.hidden.contains(field)))
    }

    pub(super) fn update_rows(
        state: &mut TableState<Self>,
        count: usize,
        closed: bool,
        cx: &mut Context<TableState<Self>>,
    ) {
        let grid = state.delegate_mut();
        let changed = grid.closed != closed;
        grid.rows = count;
        grid.closed = closed;
        if changed {
            state.refresh(cx);
            state.scroll_to_row(0, cx);
        }
        cx.notify();
    }

    fn sort(state: &mut TableState<Self>, field: Field, cx: &mut Context<TableState<Self>>) {
        let grid = state.delegate_mut();
        grid.layout.cycle(field);
        LAYOUT.set(&grid.layout, cx);
        let owner = grid.owner.clone();
        state.scroll_to_row(0, cx);
        cx.notify();
        cx.defer(move |cx| {
            let _ = owner.update(cx, Connections::rebuild);
        });
    }

    pub(super) fn toggle(state: &mut TableState<Self>, field: Option<Field>, cx: &mut Context<TableState<Self>>) {
        let grid = state.delegate_mut();
        match field {
            None => grid.layout = Layout::default(),
            Some(field) => {
                if !grid.layout.hidden.remove(&field) && grid.fields.len() > 1 {
                    grid.layout.hidden.insert(field);
                }
            }
        }
        grid.layout.reconcile();
        grid.fields = grid.layout.visible().collect();
        LAYOUT.set(&grid.layout, cx);
        state.refresh(cx);
        state.scroll_to_col(0, cx);
        cx.notify();
    }

    pub(super) fn event(
        owner: &mut Connections,
        state: Entity<TableState<Self>>,
        event: &TableEvent,
        cx: &mut Context<Connections>,
    ) {
        match event {
            TableEvent::ColumnWidthsChanged(widths) => state.update(cx, |state, cx| {
                let grid = state.delegate_mut();
                for (&field, &width) in grid.fields.iter().zip(widths) {
                    grid.layout.widths.insert(field, width.into());
                }
                LAYOUT.set(&grid.layout, cx);
            }),
            TableEvent::SelectRow(index) => {
                if let Some(item) = owner.row(*index) {
                    owner.detailed = Some(item.clone());
                    cx.notify();
                }
            }
            TableEvent::MoveColumn(..) => cx.notify(),
            _ => {}
        }
    }

    fn value(&self, row: usize, column: usize, cx: &App) -> Option<String> {
        let owner = self.owner.upgrade()?;
        let transfer = owner.read(cx).row(row)?;
        Some(self.fields.get(column)?.text(transfer))
    }
}

impl TableDelegate for Grid {
    fn columns_count(&self, _: &App) -> usize {
        self.fields.len() + usize::from(!self.closed)
    }
    fn rows_count(&self, _: &App) -> usize {
        self.rows
    }

    fn column(&self, column: usize, _: &App) -> Column {
        let Some(&field) = self.fields.get(column) else {
            return Column::new("close", "")
                .width(px(44.))
                .p_0()
                .fixed_right()
                .movable(false)
                .resizable(false)
                .selectable(false);
        };
        let (default, min) = match field {
            Field::Host => (210., 120.),
            Field::Route | Field::Rule => (220., 120.),
            Field::Process | Field::Source | Field::Destination => (176., 100.),
            Field::Start | Field::Network => (128., 80.),
            _ => (124., 84.),
        };
        let width = self
            .layout
            .widths
            .get(&field)
            .copied()
            .unwrap_or(default)
            .clamp(min, 1200.);
        let column = Column::new(format!("{field:?}"), field.label())
            .width(px(width))
            .min_width(px(min));
        if field.traffic() { column.text_right() } else { column }
    }

    /// The whole header sorts, not only the arrow beside its name.
    fn render_th(&mut self, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(&field) = self.fields.get(column) else {
            return div().into_any_element();
        };
        let theme = cx.theme();
        let direction = self.layout.sort.filter(|(key, _)| *key == field).map(|(_, down)| down);
        let (icon, color) = match direction {
            Some(true) => ("material/ArrowDownwardRounded.svg", theme.primary),
            Some(false) => ("material/ArrowUpwardRounded.svg", theme.primary),
            None => ("icons/chevrons-up-down.svg", theme.muted_foreground.opacity(0.6)),
        };
        let label = div()
            .min_w_0()
            .truncate()
            .text_color(if direction.is_some() {
                theme.primary
            } else {
                theme.foreground
            })
            .child(field.label());
        // Reaches over the cell's padding, below the text so that it receives the click.
        let target = div()
            .id("sort")
            .absolute()
            .top(px(-6.))
            .bottom(px(-6.))
            .left(px(-8.))
            .right(px(-8.))
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .role(Role::Button)
            .aria_label(match direction {
                Some(true) => format!("{} ↓", field.label()),
                Some(false) => format!("{} ↑", field.label()),
                None => field.label().to_string(),
            })
            .focus_visible(|style| style.rounded(px(6.)).border_1().border_color(theme.ring))
            .child(crate::ui::motion::wash(theme.primary.opacity(0.14), 6.))
            .on_click(cx.listener(move |state, _, _, cx| {
                // Dropping a dragged column back on itself also ends in a click.
                if !cx.has_active_drag() {
                    Self::sort(state, field, cx);
                }
            }));
        let content = crate::ui::kit::row()
            .relative()
            .size_full()
            .gap(px(4.))
            .child(target)
            .child(label)
            .child(svg().path(icon).size(px(14.)).flex_shrink_0().text_color(color));
        if field.traffic() {
            content.justify_end()
        } else {
            content
        }
        .into_any_element()
    }

    fn move_column(&mut self, from: usize, to: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        self.layout.reorder(from, to);
        self.fields = self.layout.visible().collect();
        LAYOUT.set(&self.layout, cx);
    }

    fn fit_column(&mut self, column: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Option<Pixels> {
        let field = *self.fields.get(column)?;
        let owner = self.owner.upgrade()?;
        let view = owner.read(cx);
        let mut longest = field.label().chars().count() + 3;
        for &index in &view.visible {
            if let Some(row) = view.item(index) {
                longest = longest.max(field.text(row).chars().count());
            }
        }
        Some(px(8.6 * longest as f32))
    }

    fn cell_label(&self, row: usize, col: usize, cx: &App) -> Option<SharedString> {
        self.value(row, col, cx).map(Into::into)
    }

    fn render_td(
        &mut self,
        row: usize,
        col: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        let view = owner.read(cx);
        let Some(transfer) = view.row(row) else {
            return div().into_any_element();
        };
        if let Some(&field) = self.fields.get(col) {
            let tint = match field {
                Field::Down | Field::Downloaded => cx.theme().primary,
                Field::Up | Field::Uploaded => cx.theme().secondary,
                Field::Host => cx.theme().foreground,
                _ => cx.theme().muted_foreground,
            };
            let cell = div()
                .id(("connection-cell", col))
                .w_full()
                .truncate()
                .text_size(px(13.))
                .text_color(tint)
                .cursor_pointer()
                .child(crate::ui::kit::name(field.text(transfer)))
                .tooltip(move |window, cx| {
                    let label = owner.read(cx).row(row).map_or_default(|item| field.text(item));
                    gpui_component::tooltip::Tooltip::new(label).build(window, cx)
                });
            return if field.traffic() { cell.text_right() } else { cell }.into_any_element();
        }
        let id = transfer.connection.id.clone();
        let blocked = view.closing_all || view.closing.contains(&id);
        let owner = self.owner.clone();
        button(("close", row), "×")
            .ghost()
            .tooltip(close_label())
            .disabled(blocked)
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                let _ = owner.update(cx, |view, cx| view.disconnect(id.clone(), cx));
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicking_a_header_cycles_through_both_directions_and_back() {
        let mut layout = Layout::default();
        let mut click = |field| {
            layout.cycle(field);
            layout.sort
        };
        assert_eq!(click(Field::Down), Some((Field::Down, true)));
        assert_eq!(click(Field::Down), Some((Field::Down, false)));
        assert_eq!(click(Field::Down), None);
        assert_eq!(click(Field::Host), Some((Field::Host, false)));
        assert_eq!(click(Field::Up), Some((Field::Up, true)));
    }

    #[test]
    fn reorders_visible_columns_and_recovers_old_layouts() {
        let mut layout = Layout {
            order: vec![Field::Host, Field::Down, Field::Host, Field::Route, Field::Up],
            hidden: HashSet::from([Field::Down]),
            sort: Some((Field::Down, true)),
            ..Layout::default()
        };
        layout.reconcile();
        assert_eq!(layout.order.len(), Field::ALL.len());
        assert_eq!(layout.sort, None);
        layout.reorder(0, 2);
        assert_eq!(
            layout.visible().take(3).collect::<Vec<_>>(),
            [Field::Route, Field::Up, Field::Host]
        );
        layout.hidden = Field::ALL.into();
        layout.reconcile();
        assert_eq!(layout.visible().next(), Some(Field::Host));
    }
}
