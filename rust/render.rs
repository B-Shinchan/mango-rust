//! Compositor render element assembly for borders, drop shadows, opacity, and dim overlays.

use smithay::{
    backend::renderer::{
        Color32F, ImportAll, Renderer, Texture,
        element::{
            AsRenderElements, Kind, solid::SolidColorRenderElement,
            surface::WaylandSurfaceRenderElement,
        },
    },
    desktop::Window,
    output::Output,
    render_elements,
    utils::{Logical, Point, Rectangle, Scale},
};

use crate::{
    common::types::ColorRgba,
    config::VisualConfig,
    desktop::{ClientWindow, Desktop},
    layer_shell::LayerPass,
    layout::Layout,
    window_state::Presentation,
};

const SHADOW_LAYER_ALPHAS: [f32; 4] = [0.22, 0.18, 0.14, 0.10];

render_elements! {
    pub CompositorRenderElement<R> where R: ImportAll;
    Surface = WaylandSurfaceRenderElement<R>,
    Solid = SolidColorRenderElement,
}

/// Returns the four non-overlapping outer border edge rectangles (`[top, bottom, left, right]`)
/// extending outward around `rect` by `border_px` logical pixels.
///
/// Drawing borders outside `rect` preserves exact client layout geometry while rendering full
/// corners cleanly around tiled, floating, and maximized windows.
pub(crate) fn border_edge_rects(
    rect: Rectangle<i32, Logical>,
    border_px: i32,
) -> [Rectangle<i32, Logical>; 4] {
    let b = border_px.max(0);
    let x = rect.loc.x;
    let y = rect.loc.y;
    let w = rect.size.w.max(0);
    let h = rect.size.h.max(0);
    let full_w = w.saturating_add(b.saturating_mul(2));
    [
        // Top edge (spans both top corners)
        Rectangle::new(
            (x.saturating_sub(b), y.saturating_sub(b)).into(),
            (full_w, b).into(),
        ),
        // Bottom edge (spans both bottom corners)
        Rectangle::new(
            (x.saturating_sub(b), y.saturating_add(h)).into(),
            (full_w, b).into(),
        ),
        // Left edge (between top and bottom edges)
        Rectangle::new((x.saturating_sub(b), y).into(), (b, h).into()),
        // Right edge (between top and bottom edges)
        Rectangle::new((x.saturating_add(w), y).into(), (b, h).into()),
    ]
}

/// Computes up to four nested drop-shadow layer rectangles (innermost-first for Smithay's
/// front-to-back element ordering) with progressively softer alpha falloff.
pub(crate) fn shadow_layer_rects(
    rect: Rectangle<i32, Logical>,
    size: i32,
    blur: i32,
    offset_x: i32,
    offset_y: i32,
    base_color: ColorRgba,
) -> Vec<(Rectangle<i32, Logical>, ColorRgba)> {
    let size = size.max(0);
    let blur = blur.max(0);
    if (size == 0 && blur == 0) || base_color.a <= 0.0 || rect.size.w <= 0 || rect.size.h <= 0 {
        return Vec::new();
    }
    let shifted = Rectangle::new(
        (
            rect.loc.x.saturating_add(offset_x),
            rect.loc.y.saturating_add(offset_y),
        )
            .into(),
        rect.size,
    );
    if blur == 0 {
        let expanded = expand_rect(shifted, size);
        let color = ColorRgba::new(
            base_color.r,
            base_color.g,
            base_color.b,
            (base_color.a * 0.45).clamp(0.0, 1.0),
        );
        return vec![(expanded, color)];
    }

    let mut layers = Vec::with_capacity(SHADOW_LAYER_ALPHAS.len());
    for (idx, weight) in SHADOW_LAYER_ALPHAS.iter().enumerate() {
        let step = ((idx + 1) as i32 * blur) / SHADOW_LAYER_ALPHAS.len() as i32;
        let spread = size.saturating_add(step);
        let expanded = expand_rect(shifted, spread);
        let color = ColorRgba::new(
            base_color.r,
            base_color.g,
            base_color.b,
            (base_color.a * weight).clamp(0.0, 1.0),
        );
        layers.push((expanded, color));
    }
    layers
}

fn expand_rect(rect: Rectangle<i32, Logical>, margin: i32) -> Rectangle<i32, Logical> {
    let m = margin.max(0);
    Rectangle::new(
        (rect.loc.x.saturating_sub(m), rect.loc.y.saturating_sub(m)).into(),
        (
            rect.size.w.saturating_add(m.saturating_mul(2)),
            rect.size.h.saturating_add(m.saturating_mul(2)),
        )
            .into(),
    )
}

/// Evaluates whether a managed window should render a compositor border under the current visual,
/// tag, layout, and window-rule configuration.
pub(crate) fn should_render_window_border(
    visual: &VisualConfig,
    tag_render_borders: bool,
    layout: Layout,
    tiled_count: usize,
    entry: &ClientWindow,
) -> bool {
    if visual.border_px <= 0
        || !tag_render_borders
        || entry.no_border
        || entry.allow_csd
        || entry.presentation == Presentation::Fullscreen
    {
        return false;
    }
    if !entry.floating && entry.scratchpad.is_none() {
        if visual.no_border_when_single && tiled_count <= 1 {
            return false;
        }
        if visual.monocle_no_border && layout == Layout::Monocle {
            return false;
        }
    }
    true
}

/// Evaluates whether a managed window should render drop shadows.
pub(crate) fn should_render_window_shadow(visual: &VisualConfig, entry: &ClientWindow) -> bool {
    visual.shadows
        && !entry.no_shadow
        && entry.presentation != Presentation::Fullscreen
        && (!visual.shadow_only_floating || entry.floating)
}

/// Selects the active border color for a managed window based on presentation, scratchpad, and
/// keyboard focus state.
pub(crate) fn resolve_window_border_color(
    visual: &VisualConfig,
    entry: &ClientWindow,
    is_focused: bool,
) -> ColorRgba {
    if entry.presentation == Presentation::Maximized {
        visual.maximized_screen_color
    } else if entry.scratchpad.is_some() {
        visual.scratchpad_color
    } else if is_focused {
        visual.focus_color
    } else {
        visual.border_color
    }
}

/// Resolves the effective surface opacity for a managed window, honoring per-window rule overrides
/// before falling back to the global focused/unfocused opacity settings.
pub(crate) fn resolve_window_opacity(
    visual: &VisualConfig,
    entry: &ClientWindow,
    is_focused: bool,
) -> f32 {
    let raw = if is_focused {
        entry.focused_opacity.unwrap_or(visual.focused_opacity)
    } else {
        entry.unfocused_opacity.unwrap_or(visual.unfocused_opacity)
    };
    raw.clamp(0.0, 1.0)
}

/// Resolves the optional dim overlay color drawn over a window when `dim_enable` is active.
pub(crate) fn resolve_window_dim_color(
    visual: &VisualConfig,
    is_focused: bool,
) -> Option<ColorRgba> {
    if !visual.dim_enable {
        return None;
    }
    let color = if is_focused {
        visual.dim_focused_color
    } else {
        visual.dim_unfocused_color
    };
    (color.a > 0.0).then_some(color)
}

/// Returns the premultiplied clear color for `output` (opaque black when fullscreen is active,
/// otherwise the configured `root_color`).
pub(crate) fn clear_color_for_output(desktop: &Desktop, output: &Output) -> [f32; 4] {
    if desktop.fullscreen_window(output).is_some() {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        desktop.config.visual.root_color.to_premultiplied()
    }
}

/// Collects all render elements for `output` in Smithay's front-to-back compositing order:
/// front layer-shell surfaces, windows (with dim overlays, opacity, outer borders, and drop
/// shadows), and background layer-shell surfaces.
pub(crate) fn collect_output_render_elements<R>(
    renderer: &mut R,
    desktop: &Desktop,
    output: &Output,
) -> Vec<CompositorRenderElement<R>>
where
    R: Renderer + ImportAll,
    R::TextureId: Clone + Texture + 'static,
{
    let Some(output_geo) = desktop.space.output_geometry(output) else {
        return Vec::new();
    };
    let origin = output_geo.loc;
    let output_scale = output.current_scale().fractional_scale();
    let scale = Scale::from(output_scale);

    let fullscreen = desktop.fullscreen_window(output);
    let front = if fullscreen.is_some() {
        LayerPass::Overlay
    } else {
        LayerPass::Above
    };

    let mut elements: Vec<CompositorRenderElement<R>> = desktop
        .layers
        .render_elements(renderer, output, origin, front)
        .into_iter()
        .map(CompositorRenderElement::Surface)
        .collect();

    if let Some(window) = fullscreen {
        elements.extend(
            desktop
                .fullscreen_elements(renderer, output, window, origin)
                .into_iter()
                .map(CompositorRenderElement::Surface),
        );
        return elements;
    }

    let output_name = output.name();
    let active_view = desktop.view_for(&output_name);
    let tag_idx = active_view.first();
    let layout = desktop.layout_for(&output_name, tag_idx);
    let tag_render_borders = desktop.render_borders_for(&output_name, tag_idx);
    let visual = &desktop.config.visual;
    let focused = desktop.focused();
    let commit = desktop.decoration_commit;

    let tiled_count = desktop
        .windows_slice()
        .iter()
        .filter(|entry| {
            entry.mapped
                && !entry.floating
                && entry.scratchpad.is_none()
                && entry.presentation != Presentation::Fullscreen
                && entry.output_name.as_deref() == Some(output_name.as_str())
                && entry.tags.intersects(active_view)
        })
        .count();

    let extra_margin = visual.border_px.max(0)
        + if visual.shadows {
            visual.shadows_size.max(0)
                + visual.shadows_blur.max(0)
                + visual
                    .shadows_position_x
                    .abs()
                    .max(visual.shadows_position_y.abs())
        } else {
            0
        };

    for window in desktop.space.elements().rev() {
        let Some(space_loc) = desktop.space.element_location(window) else {
            continue;
        };
        let entry = desktop
            .windows_slice()
            .iter()
            .find(|candidate| &candidate.window == window);

        let window_bbox = window_overlap_bbox(window, space_loc, entry, extra_margin);
        if !output_geo.overlaps(window_bbox) {
            continue;
        }

        let render_origin: Point<i32, Logical> = space_loc - window.geometry().loc - origin;
        let physical_origin = render_origin.to_physical_precise_round(output_scale);

        let Some(entry) = entry else {
            // Unmanaged (e.g. X11 override-redirect) surfaces render verbatim without borders.
            elements.extend(
                AsRenderElements::<R>::render_elements::<WaylandSurfaceRenderElement<R>>(
                    window,
                    renderer,
                    physical_origin,
                    scale,
                    1.0,
                )
                .into_iter()
                .map(CompositorRenderElement::Surface),
            );
            continue;
        };

        let is_focused = focused.is_some_and(|focused_win| focused_win == window);
        let opacity = resolve_window_opacity(visual, entry, is_focused);
        let logical_rect = managed_window_rect(window, space_loc, entry);
        let local_rect = Rectangle::new(logical_rect.loc - origin, logical_rect.size);

        // 1. Optional dim overlay on top of the window surface.
        if let Some(dim_color) = resolve_window_dim_color(visual, is_focused) {
            let phys = local_rect.to_physical_precise_round(output_scale);
            if phys.size.w > 0 && phys.size.h > 0 {
                elements.push(CompositorRenderElement::Solid(
                    SolidColorRenderElement::new(
                        entry.dim_id.clone(),
                        phys,
                        commit,
                        Color32F::from(dim_color.to_premultiplied()),
                        Kind::Unspecified,
                    ),
                ));
            }
        }

        // 2. Window surface tree + popups with per-window opacity.
        elements.extend(
            AsRenderElements::<R>::render_elements::<WaylandSurfaceRenderElement<R>>(
                window,
                renderer,
                physical_origin,
                scale,
                opacity,
            )
            .into_iter()
            .map(CompositorRenderElement::Surface),
        );

        // 3. Outer border edges (behind popups so menus draw cleanly over borders).
        if should_render_window_border(visual, tag_render_borders, layout, tiled_count, entry) {
            let border_color = Color32F::from(
                resolve_window_border_color(visual, entry, is_focused).to_premultiplied(),
            );
            for (edge_rect, edge_id) in border_edge_rects(local_rect, visual.border_px)
                .into_iter()
                .zip(entry.border_ids.iter())
            {
                let phys = edge_rect.to_physical_precise_round(output_scale);
                if phys.size.w > 0 && phys.size.h > 0 {
                    elements.push(CompositorRenderElement::Solid(
                        SolidColorRenderElement::new(
                            edge_id.clone(),
                            phys,
                            commit,
                            border_color,
                            Kind::Unspecified,
                        ),
                    ));
                }
            }
        }

        // 4. Stepped soft drop shadows behind the window and border.
        if should_render_window_shadow(visual, entry) {
            let layers = shadow_layer_rects(
                local_rect,
                visual.shadows_size,
                visual.shadows_blur,
                visual.shadows_position_x,
                visual.shadows_position_y,
                visual.shadows_color,
            );
            for ((shadow_rect, shadow_color), shadow_id) in
                layers.into_iter().zip(entry.shadow_ids.iter())
            {
                let phys = shadow_rect.to_physical_precise_round(output_scale);
                if phys.size.w > 0 && phys.size.h > 0 {
                    elements.push(CompositorRenderElement::Solid(
                        SolidColorRenderElement::new(
                            shadow_id.clone(),
                            phys,
                            commit,
                            Color32F::from(shadow_color.to_premultiplied()),
                            Kind::Unspecified,
                        ),
                    ));
                }
            }
        }
    }

    elements.extend(
        desktop
            .layers
            .render_elements(renderer, output, origin, LayerPass::Below)
            .into_iter()
            .map(CompositorRenderElement::Surface),
    );

    elements
}

fn managed_window_rect(
    window: &Window,
    space_loc: Point<i32, Logical>,
    entry: &ClientWindow,
) -> Rectangle<i32, Logical> {
    if entry.geometry.size.w > 0 && entry.geometry.size.h > 0 {
        entry.geometry
    } else {
        Rectangle::new(space_loc, window.geometry().size)
    }
}

fn window_overlap_bbox(
    window: &Window,
    space_loc: Point<i32, Logical>,
    entry: Option<&ClientWindow>,
    extra_margin: i32,
) -> Rectangle<i32, Logical> {
    let mut bbox = window.bbox_with_popups();
    bbox.loc += space_loc - window.geometry().loc;
    if let Some(entry) = entry {
        let managed = expand_rect(managed_window_rect(window, space_loc, entry), extra_margin);
        bbox.merge(managed)
    } else {
        bbox
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn border_edges_surround_window_without_overlapping_interior() {
        let rect = Rectangle::new((100, 200).into(), (800, 600).into());
        let [top, bottom, left, right] = border_edge_rects(rect, 4);

        assert_eq!(top, Rectangle::new((96, 196).into(), (808, 4).into()));
        assert_eq!(bottom, Rectangle::new((96, 800).into(), (808, 4).into()));
        assert_eq!(left, Rectangle::new((96, 200).into(), (4, 600).into()));
        assert_eq!(right, Rectangle::new((900, 200).into(), (4, 600).into()));

        for edge in [top, bottom, left, right] {
            assert!(!edge.overlaps(rect));
        }
        assert!(!top.overlaps(left));
        assert!(!top.overlaps(right));
        assert!(!bottom.overlaps(left));
        assert!(!bottom.overlaps(right));
    }

    #[test]
    fn shadow_layers_expand_monotonically_with_decreasing_alpha() {
        let rect = Rectangle::new((50, 50).into(), (400, 300).into());
        let base = ColorRgba::from_u32_rgba(0x0000_00ff);
        let layers = shadow_layer_rects(rect, 10, 16, 4, 6, base);

        assert_eq!(layers.len(), 4);
        assert_eq!(
            layers[0].0,
            Rectangle::new((40, 42).into(), (428, 328).into())
        );
        assert_eq!(
            layers[3].0,
            Rectangle::new((28, 30).into(), (452, 352).into())
        );
        for pair in layers.windows(2) {
            assert!(pair[1].0.size.w > pair[0].0.size.w);
            assert!(pair[1].0.size.h > pair[0].0.size.h);
            assert!(pair[1].1.a < pair[0].1.a);
        }
    }

    #[test]
    fn shadow_layers_collapse_cleanly_when_blur_or_size_is_zero() {
        let rect = Rectangle::new((0, 0).into(), (200, 100).into());
        let base = ColorRgba::from_u32_rgba(0x1122_33ff);

        assert!(shadow_layer_rects(rect, 0, 0, 0, 0, base).is_empty());
        let crisp = shadow_layer_rects(rect, 8, 0, 2, 3, base);
        assert_eq!(crisp.len(), 1);
        assert_eq!(
            crisp[0].0,
            Rectangle::new((-6, -5).into(), (216, 116).into())
        );
        assert!((crisp[0].1.a - 0.45).abs() < 1e-4);
    }

    #[test]
    fn dim_color_respects_enable_flag_and_focus() {
        let mut visual = VisualConfig::default();
        assert_eq!(resolve_window_dim_color(&visual, false), None);

        visual.dim_enable = true;
        assert_eq!(resolve_window_dim_color(&visual, true), None);
        assert_eq!(
            resolve_window_dim_color(&visual, false),
            Some(visual.dim_unfocused_color)
        );
    }
}
