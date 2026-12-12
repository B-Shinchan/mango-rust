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
            || (!self.config.tag_rules.is_empty()
                && self
                    .config
                    .resolve_tag_settings(
                        tag + 1,
                        self.monitor_match_for_output_name(&name)
                            .as_ref()
                            .map(OwnedMonitorMatch::as_match),
                    )
                    .no_render_border);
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
                cfg.focused_opacity
            } else {
                cfg.unfocused_opacity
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
            if !hide_border && cfg.border_px > 0 {
                let color = if entry.urgent {
                    cfg.urgent_color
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
        }
        elements
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
