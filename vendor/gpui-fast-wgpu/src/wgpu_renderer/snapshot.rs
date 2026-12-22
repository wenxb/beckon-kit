use super::*;

impl WgpuRenderer {
    /// Renders `scene` into a one-shot offscreen target and reads back tightly-packed
    /// straight RGBA8 pixels without disturbing swapchain presentation.
    #[cfg(not(target_family = "wasm"))]
    pub fn capture_scene_rgba(
        &mut self,
        scene: &Scene,
    ) -> anyhow::Result<(Size<DevicePixels>, Vec<u8>)> {
        anyhow::ensure!(
            !self.device_lost(),
            "GPU device was lost before scene capture"
        );
        let size = self.viewport_size();
        anyhow::ensure!(
            size.width.0 > 0 && size.height.0 > 0,
            "invalid capture viewport size: {size:?}"
        );
        let premultiplied_alpha =
            self.surface_config.alpha_mode == wgpu::CompositeAlphaMode::PreMultiplied;
        let clear_color = if premultiplied_alpha {
            wgpu::Color::TRANSPARENT
        } else {
            wgpu::Color::BLACK
        };

        let width = size.width.0 as u32;
        let height = size.height.0 as u32;
        let (target_format, mapped_pixels) = {
            let core = self
                .core_mut()
                .ok_or_else(|| anyhow::anyhow!("GPU renderer resources have been released"))?;
            anyhow::ensure!(
                width <= core.max_texture_size && height <= core.max_texture_size,
                "capture target size {size:?} exceeds maximum texture dimension {}",
                core.max_texture_size
            );
            let target_format = core.target_format;
            let texture = core
                .resources
                .device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some("snapshot_render_target"),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: target_format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            core.render_frame(scene, &view, size, clear_color, false, None)?;

            let bytes_per_row = width
                .checked_mul(4)
                .ok_or_else(|| anyhow::anyhow!("Snapshot row size overflowed"))?;
            let padded_bytes_per_row = bytes_per_row
                .checked_next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
                .ok_or_else(|| anyhow::anyhow!("Snapshot padded row size overflowed"))?;
            let buffer_size = u64::from(padded_bytes_per_row)
                .checked_mul(u64::from(height))
                .ok_or_else(|| anyhow::anyhow!("Snapshot readback buffer size overflowed"))?;
            anyhow::ensure!(
                buffer_size <= core.resources.device.limits().max_buffer_size,
                "Snapshot readback buffer size {buffer_size} exceeds maximum buffer size {}",
                core.resources.device.limits().max_buffer_size
            );

            let readback_buffer = core
                .resources
                .device
                .create_buffer(&wgpu::BufferDescriptor {
                    label: Some("snapshot_readback_buffer"),
                    size: buffer_size,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                });
            let mut encoder =
                core.resources
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("snapshot_readback_encoder"),
                    });
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &readback_buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded_bytes_per_row),
                        rows_per_image: Some(height),
                    },
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
            let submission = core
                .resources
                .queue
                .submit(std::iter::once(encoder.finish()))
                .ok_or_else(|| anyhow::anyhow!("Snapshot readback submission did not start"))?;
            let (sender, receiver) = std::sync::mpsc::channel();
            readback_buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    let _ = sender.send(result);
                });
            core.resources
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: Some(submission),
                    timeout: Some(std::time::Duration::from_secs(30)),
                })
                .map_err(|error| anyhow::anyhow!("Failed to wait for scene snapshot: {error}"))?;
            receiver
                .recv_timeout(std::time::Duration::from_secs(30))
                .map_err(|error| anyhow::anyhow!("Failed to receive snapshot map result: {error}"))?
                .map_err(|error| anyhow::anyhow!("Failed to map snapshot buffer: {error}"))?;

            let mapped_data = readback_buffer
                .slice(..)
                .get_mapped_range()
                .map_err(|error| anyhow::anyhow!("Failed to map snapshot buffer: {error}"))?;
            let pixel_capacity = usize::try_from(u64::from(bytes_per_row) * u64::from(height))
                .map_err(|_| anyhow::anyhow!("Snapshot image size exceeds addressable memory"))?;
            let mut pixels = Vec::with_capacity(pixel_capacity);
            for row in mapped_data
                .chunks_exact(padded_bytes_per_row as usize)
                .take(height as usize)
            {
                pixels.extend_from_slice(&row[..bytes_per_row as usize]);
            }
            drop(mapped_data);
            readback_buffer.unmap();
            readback_buffer.destroy();
            texture.destroy();
            (target_format, pixels)
        };

        if let Some(error) = self
            .device_errors
            .observe_error(&mut self.observed_error_generation)
        {
            anyhow::bail!("GPU error during scene snapshot: {error}");
        }

        let mut pixels = mapped_pixels;
        let is_bgra = matches!(
            target_format,
            wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb
        );
        if is_bgra || premultiplied_alpha {
            for pixel in pixels.chunks_exact_mut(4) {
                if is_bgra {
                    pixel.swap(0, 2);
                }
                let alpha = u16::from(pixel[3]);
                if premultiplied_alpha && alpha > 0 && alpha < 255 {
                    pixel[0] = ((u16::from(pixel[0]) * 255 + alpha / 2) / alpha).min(255) as u8;
                    pixel[1] = ((u16::from(pixel[1]) * 255 + alpha / 2) / alpha).min(255) as u8;
                    pixel[2] = ((u16::from(pixel[2]) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
            }
        }
        Ok((size, pixels))
    }

    #[cfg(target_family = "wasm")]
    pub fn capture_scene_rgba(
        &mut self,
        _scene: &Scene,
    ) -> anyhow::Result<(Size<DevicePixels>, Vec<u8>)> {
        anyhow::bail!("Offscreen scene capture is unsupported on WASM")
    }
}
