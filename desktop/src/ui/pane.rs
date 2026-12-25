//! Use a normal layout pass for content whose height depends on wrapping or sibling cards.
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement as _, Pixels, Render, Size,
    StyleRefinement, Styled as _, WeakEntity, Window, div,
};
use std::{cell::Cell, rc::Rc};

pub(super) struct Pane<V: 'static> {
    view: Entity<Body<V>>,
    height: Rc<Cell<Option<Measurement>>>,
}

#[derive(Clone, Copy)]
struct Measurement {
    viewport: Size<Pixels>,
    scale: f32,
    height: Pixels,
}

type Draw<V> = dyn Fn(&V, &Window, &Context<V>) -> Div;

struct Body<V: 'static> {
    owner: WeakEntity<V>,
    draw: Box<Draw<V>>,
}

impl<V: 'static> Render for Body<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.owner
            .update(cx, |owner, cx| (self.draw)(owner, window, cx))
            .unwrap_or_else(|_| div())
    }
}

impl<V: 'static> Pane<V> {
    pub(super) fn new(cx: &mut Context<V>, draw: impl Fn(&V, &Window, &Context<V>) -> Div + 'static) -> Self {
        let owner = cx.weak_entity();
        let view = cx.new(|_| Body {
            owner,
            draw: Box::new(draw),
        });
        Self {
            view,
            height: Rc::default(),
        }
    }

    pub(super) fn invalidate(&self, cx: &mut App) {
        self.height.set(None);
        self.repaint(cx);
    }

    pub(super) fn repaint(&self, cx: &mut App) {
        cx.notify(self.view.entity_id());
    }

    pub(super) fn fixed(&self, style: StyleRefinement) -> AnyElement {
        self.view.clone().cached(style).into_any_element()
    }

    pub(super) fn header(&self) -> AnyElement {
        self.fixed(
            StyleRefinement::default()
                .w_full()
                .h(gpui::px(super::kit::HEADER_HEIGHT))
                .flex_shrink_0(),
        )
    }

    pub(super) fn scroll_listener(
        &self,
        wheel: &super::wheel::Wheel,
        scroll: &gpui::UniformListScrollHandle,
    ) -> impl Fn(&gpui::ScrollEvent, &mut Window, &mut App) + use<V> {
        wheel.listener_for(&scroll.0.borrow().base_handle, self.view.downgrade())
    }

    pub(super) fn measured(&self, window: &Window) -> Div {
        let viewport = window.viewport_size();
        let scale = window.scale_factor();
        let container = div().w_full().flex_shrink_0();
        if let Some(size) = self.height.get()
            && size.viewport == viewport
            && size.scale == scale
        {
            return container.child(self.fixed(StyleRefinement::default().w_full().h(size.height)));
        }
        let height = Rc::clone(&self.height);
        container
            .child(self.view.clone())
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first() {
                    height.set(Some(Measurement {
                        viewport,
                        scale,
                        height: bounds.size.height,
                    }));
                }
            })
    }
}
