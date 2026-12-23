//! Draws Rune's liquid-glass lens into `El::effect` slots on the notes window.
//! The lens samples the app's own pixels behind each slot: notes under the
//! floating search bar and composer, not the desktop behind the window.

use rune::compose::{Compositor, DeviceKey, Frame};
use rune::render::{EffectPhase, KIND_EFFECT};
use rune_fx::{Fx, FxFrame, FxLayer, FxOptions, FxRenderer, FxSlot, LensParams, Shape, rgb};

use crate::State;

pub const GLASS_SEARCH: u32 = 1;
pub const GLASS_COMPOSER: u32 = 4;

fn lens_layer(mark: u32, shape: Shape, data: [f32; 4]) -> FxLayer {
    // Navigation glass stays clearer so notes read through it as they scroll.
    // The composer is text-heavy, so it uses the more frosted regular variant.
    let (bevel, depth, shadow, rim, dispersion, tint, tint_amount) = if mark == GLASS_COMPOSER {
        (14.0, 18.0, 0.22, 1.70, 0.20, rgb(0xf6f7f8), 0.04)
    } else {
        // macOS search pills read lighter than the chrome around them.
        (16.0, 22.0, 0.10, 0.70, 0.26, rgb(0xffffff), 0.35)
    };
    Fx::lens(LensParams {
        frost: data[3],
        veil: data[0],
        bevel,
        depth,
        dispersion,
        magnification: 1.07,
        shadow,
        rim,
        tint,
        tint_amount,
        ..Default::default()
    })
    .on(shape)
}

struct FxCache {
    device_key: DeviceKey,
    format: rune::wgpu::TextureFormat,
    fx: FxRenderer,
    compiled_pipelines: usize,
}

#[derive(Default)]
pub struct Gfx {
    fx: Option<FxCache>,
}

impl Compositor<State> for Gfx {
    fn release_gpu(&mut self) {
        self.fx = None;
    }

    fn render(&mut self, f: &mut Frame<'_, State>) {
        let (device, queue, size) = (f.device, f.queue, f.size);
        let mut at: Vec<u32> = Vec::new();
        let mut layers: Vec<FxLayer> = Vec::new();
        let mut placements: Vec<FxSlot> = Vec::new();
        {
            let paint = f.rt.paint_buffers_mut();
            for (n, i) in paint.instances.iter().enumerate() {
                if i.params[1] != KIND_EFFECT {
                    continue;
                }
                let mark = paint.marks.get(n).copied().unwrap_or(0) & 0xff;
                if !matches!(mark, GLASS_SEARCH | GLASS_COMPOSER) {
                    continue;
                }
                let k = i.params[3];
                let [x, y, w, h] = i.rect.map(|v| v / k);
                let r = i.radii.iter().fold(0.0f32, |a, v| a.max(v.abs())) / k;
                at.push(n as u32);
                layers.push(lens_layer(mark, Shape::rounded(x, y, w, h, r), i.uv));
                placements.push(FxSlot::default().scale(k).clip(i.clip, i.fade));
            }
        }
        let device_key = f.device_key();
        if self
            .fx
            .as_ref()
            .is_none_or(|c| c.device_key != device_key || c.format != f.format)
        {
            self.fx = None;
            let cache = f.pipeline_cache();
            let fx = FxRenderer::with_pipeline_cache(
                device,
                f.format,
                FxOptions { dither: true },
                cache.as_ref(),
            );
            self.fx = Some(FxCache {
                device_key,
                format: f.format,
                fx,
                compiled_pipelines: 0,
            });
        }
        let cache_entry = self.fx.as_mut().unwrap();
        let fx = &mut cache_entry.fx;
        fx.add_format(device, f.ui.layer_format());
        fx.set_srgb_blend(f.srgb_blend());
        fx.prepare_with_encoder(
            device,
            queue,
            f.encoder,
            &FxFrame {
                viewport: [size.0, size.1],
                scale: 1.0,
                layers: &layers,
                backdrop: None,
                sources: &[],
            },
            &placements,
        );
        let clear = f.rt.clear_color();
        f.prepare_ui();
        f.ui.draw_with_backdrop(f.encoder, f.target, clear, &mut |phase, s| {
            let Some(k) = at.iter().position(|n| *n == s.index) else {
                return;
            };
            match phase {
                EffectPhase::Backdrop(enc) => {
                    if let Some(bd) = s.backdrop {
                        fx.blur_backdrop(device, queue, enc, bd, k);
                    }
                }
                EffectPhase::Draw(pass) => fx.draw_layer_in(pass, s.format, s.origin, k),
            }
        });
        let compiled = fx.compiled_pipeline_count();
        if compiled != cache_entry.compiled_pipelines {
            cache_entry.compiled_pipelines = compiled;
            f.note_pipeline_compiled();
        }
    }
}
