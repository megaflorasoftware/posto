use gpui_kit::{prelude::*, *};

/// Keeps a row in view while the page it heads scrolls under it.
///
/// Give it the top edge of a relative container, after the container's other
/// children so it draws over them. It stops at the container's end.
pub fn sticky(row: impl IntoElement) -> impl IntoElement {
    div().absolute().inset_0().child(Sticky {
        row: row.into_any_element(),
        bottom: false,
    })
}

/// [`sticky`], at the bottom of what's in view.
pub fn sticky_bottom(row: impl IntoElement) -> impl IntoElement {
    div().absolute().inset_0().child(Sticky {
        row: row.into_any_element(),
        bottom: true,
    })
}

struct Sticky {
    row: AnyElement,
    bottom: bool,
}

impl Element for Sticky {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = relative(1.).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let available = size(
            AvailableSpace::Definite(bounds.size.width),
            AvailableSpace::MinContent,
        );
        let height = self.row.layout_as_root(available, window, cx).height;
        let visible = window.content_mask().bounds;
        let visible_top = match self.bottom {
            true => visible.bottom() - height,
            false => visible.top(),
        };
        let lowest = (bounds.bottom() - height).max(bounds.top());
        let top = visible_top.clamp(bounds.top(), lowest);
        self.row.prepaint_at(point(bounds.left(), top), window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.row.paint(window, cx);
    }
}
