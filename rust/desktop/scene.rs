//! Native and nested outputs share the same client stacking and styling.
use super::*;
use crate::common::types::ColorRgba;
use smithay::{
    backend::renderer::element::{
        Kind, Wrap,
        solid::{SolidColorBuffer, SolidColorRenderElement},
    },
    desktop::space::SpaceRenderElements,
};

pub(crate) type SceneElement<R> = SpaceRenderElements<R, SolidColorRenderElement>;

const SHADOW_LAYER_ALPHAS: [f32; 4] = [0.22, 0.18, 0.14, 0.10];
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
fn edges(size: smithay::utils::Size<i32, Logical>, b: i32) -> [Rectangle<i32, Logical>; 4] {
    let (w, h) = (size.w, size.h);
    [
        ((-b, -b), (w + 2 * b, b)),
        ((-b, h), (w + 2 * b, b)),
        ((-b, 0), (b, h)),
        ((w, 0), (b, h)),
    ]
    .map(|(pos, size)| Rectangle::new(pos.into(), size.into()))
}

impl Desktop {
    pub(crate) fn scene<R: Renderer + ImportAll>(
        &self,
        renderer: &mut R,
        output: &Output,
    ) -> Vec<SceneElement<R>>
    where
        R::TextureId: Clone + Texture + 'static,
    {
        let mut elements = Vec::new();
        let Some(bounds) = self.space.output_geometry(output) else {
            return elements;
        };
        let scale = output.current_scale().fractional_scale();
        let cfg = &self.config.layout;
        let name = output.name();
        let tag = self.view_for(&name).first();
        let hide_border = (cfg.monocle_no_border && self.layout_for(&name, tag) == Layout::Monocle)
            || (cfg.no_border_when_single && self.space.elements_for_output(output).count() == 1)
            || !self.output_states.render_borders_for(&name, tag);
        let focused = self.focused();
        for window in self.space.elements().rev() {
            if !self
                .space
                .element_bbox(window)
                .is_some_and(|b| b.overlaps(bounds))
            {
                continue;
            }
            let Some(entry) = self.windows.iter().find(|e| &e.window == window) else {
                continue;
            };
            let Some(location) = self.space.element_location(window) else {
                continue;
            };
            let origin = location - bounds.loc;
            let geometry = window.geometry();
            let active = focused == Some(window);
            let alpha = if active {
                entry.focused_opacity.unwrap_or(cfg.focused_opacity)
            } else {
                entry.unfocused_opacity.unwrap_or(cfg.unfocused_opacity)
            };
            let mut solids = entry.effects.borrow_mut();
            let solid =
                |buf: &mut SolidColorBuffer, rect: Rectangle<i32, Logical>, color: ColorRgba| {
                    buf.update(rect.size, color.to_premultiplied());
                    SceneElement::<R>::Element(Wrap::from(SolidColorRenderElement::from_buffer(
                        buf,
                        (rect.loc + origin).to_physical_precise_round(scale),
                        scale,
                        1.,
                        Kind::Unspecified,
                    )))
                };
            if cfg.dim_enable {
                let tint = if active {
                    cfg.dim_focused_color
                } else {
                    cfg.dim_unfocused_color
                };
                if tint.a > 0. {
                    elements.push(solid(
                        &mut solids[4],
                        Rectangle::from_size(geometry.size),
                        tint,
                    ));
                }
            }
            let surfaces: Vec<WaylandSurfaceRenderElement<R>> = window.render_elements(
                renderer,
                (origin - geometry.loc).to_physical_precise_round(scale),
                scale.into(),
                alpha,
            );
            elements.extend(surfaces.into_iter().map(SceneElement::Surface));
            if !hide_border
                && !entry.no_border
                && !entry.allow_csd
                && entry.presentation != Presentation::Fullscreen
                && cfg.border_px > 0
            {
                let color = if entry.urgent {
                    cfg.urgent_color
                } else if entry.presentation == Presentation::Maximized {
                    cfg.maximized_screen_color
                } else if entry.scratchpad.is_some() {
                    cfg.scratchpad_color
                } else if active {
                    cfg.focus_color
                } else {
                    cfg.border_color
                };
                for (rect, buf) in edges(geometry.size, cfg.border_px)
                    .into_iter()
                    .zip(solids.iter_mut())
                {
                    elements.push(solid(buf, rect, color));
                }
            }
            if cfg.shadows
                && !entry.no_shadow
                && entry.presentation != Presentation::Fullscreen
                && (!cfg.shadow_only_floating || entry.floating)
            {
                for ((rect, color), buf) in shadow_layer_rects(
                    Rectangle::from_size(geometry.size),
                    cfg.shadows_size,
                    cfg.shadows_blur,
                    cfg.shadows_position_x,
                    cfg.shadows_position_y,
                    cfg.shadows_color,
                )
                .into_iter()
                .zip(&mut solids[5..])
                {
                    elements.push(solid(buf, rect, color));
                }
            }
        }
        elements
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
    fn visual_settings_round_trip_and_invalid_values_preserve_previous_state() {
        let mut cfg = MangoConfig::default();
        cfg.apply_runtime_option("focused_opacity", "0.8").unwrap();
        cfg.apply_runtime_option("unfocused_opacity", "0.4")
            .unwrap();
        cfg.apply_runtime_option("border_px", "6").unwrap();
        cfg.apply_runtime_option("focus_color", "0x66ccffff")
            .unwrap();
        cfg.apply_runtime_option("dim_enable", "1").unwrap();
        assert_eq!(cfg.layout.focused_opacity, 0.8);
        assert_eq!(cfg.layout.unfocused_opacity, 0.4);
        assert_eq!(cfg.layout.focus_color.to_u32_rgba(), 0x66ccffff);
        assert_eq!(cfg.layout.border_px, 6);
        assert!(cfg.layout.dim_enable);
        let before = cfg.layout.clone();
        for (key, val) in [
            ("border_px", "-1"),
            ("focused_opacity", "NaN"),
            ("dim_unfocused_color", "invalid"),
        ] {
            assert!(cfg.apply_runtime_option(key, val).is_err());
            assert_eq!(cfg.layout, before);
        }
    }
    #[test]
    fn border_edges_cover_only_the_outer_ring() {
        let rects = edges((400, 200).into(), 4);
        let client = Rectangle::from_size((400, 200).into());
        for (i, r) in rects.iter().enumerate() {
            assert!(r.intersection(client).is_none());
            assert!(
                rects[..i]
                    .iter()
                    .all(|other| r.intersection(*other).is_none())
            );
        }
        assert_eq!(
            rects.iter().map(|r| r.size.w * r.size.h).sum::<i32>(),
            408 * 208 - 400 * 200
        );
    }
}
