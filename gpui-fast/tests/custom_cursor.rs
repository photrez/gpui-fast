use gpui::{
    custom_cursor::{rasterize_custom_cursor, resample_rgba_to_format, CursorPixelFormat},
    div, point,
    prelude::FluentBuilder,
    px, size, ActiveCursor, App, Context, CursorStyle, CustomCursorFrame, CustomCursorId,
    CustomCursorSpec, HitboxBehavior, HitboxId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Styled, TestAppContext, Window,
};
use smallvec::smallvec;
use std::{cell::Cell, rc::Rc, sync::Arc};

fn make_spec(width: u32, height: u32, fallback: CursorStyle) -> CustomCursorSpec {
    let mut rgba = vec![0u8; (width * height * 4) as usize];
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.copy_from_slice(&[255, 255, 255, 255]);
    }
    CustomCursorSpec {
        logical_size: size(px(32.0), px(32.0)),
        hotspot: point(px(16.0), px(8.0)),
        frames: smallvec![CustomCursorFrame {
            width,
            height,
            rgba: Arc::from(rgba),
        }],
        fallback,
    }
}

#[test]
fn custom_cursor_spec_validation_and_premultiplied_resample() {
    assert_eq!(std::mem::size_of::<CustomCursorId>(), 4);
    assert_eq!(std::mem::size_of::<Option<CustomCursorId>>(), 4);

    let mut spec = make_spec(64, 64, CursorStyle::Crosshair);
    assert!(spec.validate().is_ok());

    let (pixels, hot_x, hot_y) =
        rasterize_custom_cursor(&spec, 48, 48, CursorPixelFormat::StraightBgra8).unwrap();
    assert_eq!(pixels.len(), 48 * 48 * 4);
    assert_eq!((hot_x, hot_y), (24, 12));

    // Opaque white next to transparent black must stay white at ~50% alpha with zero dark halo.
    let edge = [255, 255, 255, 255, 0, 0, 0, 0];
    let straight = resample_rgba_to_format(&edge, 2, 1, 1, 1, CursorPixelFormat::StraightBgra8);
    assert_eq!(straight[0], 255);
    assert_eq!(straight[1], 255);
    assert_eq!(straight[2], 255);
    assert!((127..=128).contains(&straight[3]));

    let premult_le =
        resample_rgba_to_format(&edge, 2, 1, 1, 1, CursorPixelFormat::PremultipliedBgra8);
    assert!(premult_le[0] <= premult_le[3]);
    assert!(premult_le[1] <= premult_le[3]);
    assert!(premult_le[2] <= premult_le[3]);

    let premult_be =
        resample_rgba_to_format(&edge, 2, 1, 1, 1, CursorPixelFormat::PremultipliedArgb8);
    assert_eq!(premult_be[0], premult_le[3]);
    assert_eq!(premult_be[1], premult_le[2]);
    assert_eq!(premult_be[2], premult_le[1]);
    assert_eq!(premult_be[3], premult_le[0]);

    spec.hotspot = point(px(33.0), px(0.0));
    assert!(spec.validate().is_err());

    spec.hotspot = point(px(16.0), px(8.0));
    spec.logical_size = size(px(0.0), px(32.0));
    assert!(spec.validate().is_err());

    spec.logical_size = size(px(32.0), px(32.0));
    spec.frames.clear();
    assert!(spec.validate().is_err());
}

struct DeclarativeCursorView {
    custom_id: CustomCursorId,
    show_overlay: bool,
}

impl Render for DeclarativeCursorView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size(px(300.0))
            .child(
                div()
                    .size(px(200.0))
                    .cursor(CursorStyle::IBeam)
                    .custom_cursor(self.custom_id),
            )
            .when(self.show_overlay, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .occlude()
                        .cursor(CursorStyle::PointingHand),
                )
            })
    }
}

#[gpui::test]
fn style_custom_cursor_precedence_and_overlay_occlude(cx: &mut TestAppContext) {
    let custom_id = cx.update(|cx| {
        cx.register_custom_cursor(make_spec(32, 32, CursorStyle::Crosshair))
            .unwrap()
    });
    let (view, cx) = cx.add_window_view(|window, _cx| {
        window.activate_window();
        DeclarativeCursorView {
            custom_id,
            show_overlay: false,
        }
    });
    cx.simulate_window_hover(true);
    cx.refresh().unwrap();

    // Custom cursor takes precedence over mouse_cursor on the same element.
    cx.simulate_mouse_move(point(px(50.0), px(50.0)), None, Default::default());
    assert_eq!(cx.active_cursor(), ActiveCursor::Custom(custom_id));

    // Outside the custom-cursor element falls back to Arrow.
    cx.simulate_mouse_move(point(px(250.0), px(250.0)), None, Default::default());
    assert_eq!(cx.active_cursor(), ActiveCursor::System(CursorStyle::Arrow));

    // Occluding overlay overrides the underlying custom cursor even without mouse move.
    cx.simulate_mouse_move(point(px(50.0), px(50.0)), None, Default::default());
    assert_eq!(cx.active_cursor(), ActiveCursor::Custom(custom_id));
    view.update(cx, |this, cx| {
        this.show_overlay = true;
        cx.notify();
    });
    cx.refresh().unwrap();
    assert_eq!(
        cx.active_cursor(),
        ActiveCursor::System(CursorStyle::PointingHand)
    );

    // Closing overlay restores underlying custom cursor without mouse move.
    view.update(cx, |this, cx| {
        this.show_overlay = false;
        cx.notify();
    });
    cx.refresh().unwrap();
    assert_eq!(cx.active_cursor(), ActiveCursor::Custom(custom_id));

    cx.update(|_, cx| cx.unregister_custom_cursor(custom_id));
}

struct HitboxCanvasElement {
    hitbox_slot: Rc<Cell<Option<HitboxId>>>,
    initial_cursor: ActiveCursor,
    capture_slot: Rc<Cell<bool>>,
}

impl gpui::Element for HitboxCanvasElement {
    type RequestLayoutState = ();
    type PrepaintState = gpui::Hitbox;

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size.width = px(150.0).into();
        style.size.height = px(200.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut (),
        window: &mut Window,
        _cx: &mut App,
    ) -> gpui::Hitbox {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.hitbox_slot.set(Some(hitbox.id));
        if self.capture_slot.get() {
            window.capture_pointer(hitbox.id);
        }
        hitbox
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut (),
        hitbox: &mut gpui::Hitbox,
        window: &mut Window,
        _cx: &mut App,
    ) {
        window.set_active_cursor(self.initial_cursor, hitbox);
    }
}

struct ImperativeCursorView {
    hitbox_slot: Rc<Cell<Option<HitboxId>>>,
    capture_slot: Rc<Cell<bool>>,
    paint_cursor: ActiveCursor,
    render_count: Rc<Cell<usize>>,
}

impl Render for ImperativeCursorView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        div()
            .flex()
            .size(px(300.0))
            .child(HitboxCanvasElement {
                hitbox_slot: self.hitbox_slot.clone(),
                initial_cursor: self.paint_cursor,
                capture_slot: self.capture_slot.clone(),
            })
            // Sibling painted AFTER canvas with its own system cursor.
            .child(div().w(px(150.0)).h(px(200.0)).cursor(CursorStyle::IBeam))
    }
}

#[gpui::test]
fn hitbox_override_zero_redraw_capture_precedence_and_draw_cleanup(cx: &mut TestAppContext) {
    let tool_a = cx.update(|cx| {
        cx.register_custom_cursor(make_spec(32, 32, CursorStyle::Crosshair))
            .unwrap()
    });
    let tool_b = cx.update(|cx| {
        cx.register_custom_cursor(make_spec(32, 32, CursorStyle::OpenHand))
            .unwrap()
    });
    let hitbox_slot = Rc::new(Cell::new(None));
    let capture_slot = Rc::new(Cell::new(false));
    let render_count = Rc::new(Cell::new(0));

    let (view, cx) = cx.add_window_view(|window, _cx| {
        window.activate_window();
        ImperativeCursorView {
            hitbox_slot: hitbox_slot.clone(),
            capture_slot: capture_slot.clone(),
            paint_cursor: ActiveCursor::Custom(tool_a),
            render_count: render_count.clone(),
        }
    });
    cx.simulate_window_hover(true);
    cx.refresh().unwrap();

    // Hover canvas -> painted custom cursor tool_a.
    cx.simulate_mouse_move(point(px(40.0), px(40.0)), None, Default::default());
    assert_eq!(cx.active_cursor(), ActiveCursor::Custom(tool_a));

    let renders_before = render_count.get();
    let hitbox_id = hitbox_slot.get().expect("canvas hitbox registered");

    // Imperative override updates platform cursor immediately with 0 redraws.
    cx.update(|window, cx| {
        window.set_hitbox_cursor(hitbox_id, ActiveCursor::Custom(tool_b), cx);
    });
    assert_eq!(cx.active_cursor(), ActiveCursor::Custom(tool_b));
    assert_eq!(render_count.get(), renders_before);

    // Imperative ActiveCursor::Hidden also applies with 0 redraws.
    cx.update(|window, cx| {
        window.set_hitbox_cursor(hitbox_id, ActiveCursor::Hidden, cx);
    });
    assert_eq!(cx.active_cursor(), ActiveCursor::Hidden);
    assert_eq!(render_count.get(), renders_before);

    // Capture pointer and move outside canvas onto sibling (painted later with IBeam):
    // captured hitbox must keep its cursor override over sibling hitboxes!
    capture_slot.set(true);
    cx.update(|window, cx| {
        window.capture_pointer(hitbox_id);
        window.set_hitbox_cursor(hitbox_id, ActiveCursor::Custom(tool_b), cx);
    });
    cx.simulate_mouse_move(
        point(px(220.0), px(40.0)),
        Some(MouseButton::Left),
        Default::default(),
    );
    assert_eq!(cx.active_cursor(), ActiveCursor::Custom(tool_b));

    // A frame redraw clears stale live_cursor_overrides and re-seeds from paint (tool_a),
    // while re-bound capture still wins over the sibling IBeam hitbox!
    view.update(cx, |_, cx| cx.notify());
    cx.refresh().unwrap();
    assert_eq!(cx.active_cursor(), ActiveCursor::Custom(tool_a));

    // Releasing capture over sibling immediately yields to sibling's IBeam cursor.
    capture_slot.set(false);
    cx.simulate_mouse_up(
        point(px(220.0), px(40.0)),
        MouseButton::Left,
        Default::default(),
    );
    assert_eq!(cx.active_cursor(), ActiveCursor::System(CursorStyle::IBeam));
}
