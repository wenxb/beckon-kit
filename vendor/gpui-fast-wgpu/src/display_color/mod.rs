//! Display 1D Tone Response Curve (TRC) lookup table and GPU present pass.
//!
//! Converts GPUI's rendered sRGB output into the active monitor's ICC TRC encoding
//! at the final swapchain present step without shifting gamut primaries or affecting
//! offscreen captures/headless rendering.

mod lut;
#[cfg(test)]
mod tests;

pub use lut::DisplayColorLut;

use crate::WgpuContext;
use bytemuck::{Pod, Zeroable};
use gpui::{DevicePixels, Size};
use lut::{LUT_LEN, identity_lut_rows};
use std::sync::Arc;
use wgpu::util::DeviceExt as _;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct DisplayColorParams {
    enabled: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
    lut: [[f32; 4]; LUT_LEN],
}

impl DisplayColorParams {
    fn identity() -> Self {
        Self {
            enabled: 0,
            pad0: 0,
            pad1: 0,
            pad2: 0,
            lut: identity_lut_rows(),
        }
    }

    fn from_lut(lut: &DisplayColorLut) -> Self {
        Self {
            enabled: 1,
            pad0: 0,
            pad1: 0,
            pad2: 0,
            lut: lut.table,
        }
    }
}

/// Manages the GPU 1D LUT uniform state and optional offscreen target used when
/// presenting a display-profiled frame without active backdrop effects.
pub(crate) struct DisplayColorPass {
    color_layout: wgpu::BindGroupLayout,
    scene_layout: wgpu::BindGroupLayout,
    identity_bind_group: wgpu::BindGroup,
    active_buffer: wgpu::Buffer,
    active_bind_group: wgpu::BindGroup,
    active_lut: Option<Arc<DisplayColorLut>>,
    target_format: wgpu::TextureFormat,
    can_present_offscreen: bool,
    present_pipeline: Option<wgpu::RenderPipeline>,
    scene_target: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl DisplayColorPass {
    pub(crate) fn new(context: &WgpuContext, target_format: wgpu::TextureFormat) -> Self {
        let device = &context.device;
        let required =
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let can_present_offscreen = context
            .adapter
            .get_texture_format_features(target_format)
            .allowed_usages
            .contains(required);

        let color_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("display_color_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                        DisplayColorParams,
                    >() as u64),
                },
                count: None,
            }],
        });

        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("display_color_scene_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });

        let identity_params = DisplayColorParams::identity();
        let identity_bytes = bytemuck::bytes_of(&identity_params);
        let identity_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("display_color_identity_params"),
            contents: identity_bytes,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let identity_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("display_color_identity_bindings"),
            layout: &color_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: identity_buffer.as_entire_binding(),
            }],
        });

        let active_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("display_color_active_params"),
            contents: identity_bytes,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let active_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("display_color_active_bindings"),
            layout: &color_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: active_buffer.as_entire_binding(),
            }],
        });

        Self {
            color_layout,
            scene_layout,
            identity_bind_group,
            active_buffer,
            active_bind_group,
            active_lut: None,
            target_format,
            can_present_offscreen,
            present_pipeline: None,
            scene_target: None,
        }
    }

    pub(crate) fn color_layout(&self) -> &wgpu::BindGroupLayout {
        &self.color_layout
    }

    pub(crate) fn is_active(&self) -> bool {
        self.active_lut.is_some() && self.can_present_offscreen
    }

    pub(crate) fn bind_group(&self, apply_display_trc: bool) -> &wgpu::BindGroup {
        if apply_display_trc && self.active_lut.is_some() {
            &self.active_bind_group
        } else {
            &self.identity_bind_group
        }
    }

    pub(crate) fn set_lut(
        &mut self,
        queue: &wgpu::Queue,
        lut: Option<Arc<DisplayColorLut>>,
    ) -> bool {
        if self.active_lut == lut {
            return false;
        }
        let params = match &lut {
            Some(lut) => DisplayColorParams::from_lut(lut),
            None => DisplayColorParams::identity(),
        };
        queue.write_buffer(&self.active_buffer, 0, bytemuck::bytes_of(&params));
        if lut.is_none() {
            self.scene_target = None;
        }
        self.active_lut = lut;
        true
    }

    pub(crate) fn invalidate_target(&mut self) {
        self.scene_target = None;
    }

    pub(crate) fn prepare_scene(
        &mut self,
        device: &wgpu::Device,
        size: Size<DevicePixels>,
    ) -> Option<&wgpu::TextureView> {
        if !self.is_active() {
            return None;
        }
        if self.present_pipeline.is_none() {
            self.present_pipeline = Some(create_present_pipeline(
                device,
                self.target_format,
                &self.scene_layout,
                &self.color_layout,
            ));
        }
        let width = size.width.0.max(1) as u32;
        let height = size.height.0.max(1) as u32;
        let same_size = self
            .scene_target
            .as_ref()
            .is_some_and(|(tex, _)| tex.width() == width && tex.height() == height);
        if !same_size {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("display_color_scene"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.target_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.scene_target = Some((texture, view));
        }
        self.scene_target.as_ref().map(|(_, view)| view)
    }

    pub(crate) fn present(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
    ) {
        let (_, scene_view) = self
            .scene_target
            .as_ref()
            .expect("prepared display_color scene target");
        let pipeline = self
            .present_pipeline
            .as_ref()
            .expect("prepared display_color present pipeline");
        present_textured_scene(
            device,
            encoder,
            pipeline,
            &self.scene_layout,
            scene_view,
            &self.active_bind_group,
            target_view,
            "display_color_present",
        );
    }
}

pub(crate) fn create_present_pipeline(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    scene_layout: &wgpu::BindGroupLayout,
    color_layout: &wgpu::BindGroupLayout,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("backdrop_present_shader"),
        source: wgpu::ShaderSource::Wgsl(include_str!("../backdrop/present.wgsl").into()),
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("backdrop_present"),
        bind_group_layouts: &[Some(scene_layout), Some(color_layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("backdrop_present"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_fullscreen"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_present"),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn present_textured_scene(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::RenderPipeline,
    scene_layout: &wgpu::BindGroupLayout,
    scene_view: &wgpu::TextureView,
    color_bind_group: &wgpu::BindGroup,
    target_view: &wgpu::TextureView,
    label: &str,
) {
    let scene_bindings = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(label),
        layout: scene_layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::TextureView(scene_view),
        }],
    });
    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target_view,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
            depth_slice: None,
        })],
        depth_stencil_attachment: None,
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &scene_bindings, &[]);
    pass.set_bind_group(1, color_bind_group, &[]);
    pass.draw(0..3, 0..1);
}
