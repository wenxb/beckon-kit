use super::*;

impl WgpuRendererCore {
    pub(super) fn record_frame(
        &mut self,
        scene: &Scene,
        frame_view: &wgpu::TextureView,
        size: Size<DevicePixels>,
        present: crate::fast::frame::PresentTarget<'_>,
        clear_color: wgpu::Color,
    ) -> Result<wgpu::SubmissionIndex> {
        if true {
            return crate::fast::frame::record_frame(self, scene, frame_view, present, clear_color);
        }
        let use_backdrop = matches!(present, crate::fast::frame::PresentTarget::Backdrop { .. });
        let mut instance_offset = 0;
        let instance_bindings = self
            .write_instances(scene, &mut instance_offset)
            .with_context(|| {
                format!(
                    "scene too large: {} paths, {} shadows, {} quads, {} underlines, {} monochrome sprites, {} subpixel sprites, {} polychrome sprites",
                    scene.paths.len(),
                    scene.shadows.len(),
                    scene.quads.len(),
                    scene.underlines.len(),
                    scene.monochrome_sprites.len(),
                    scene.subpixel_sprites.len(),
                    scene.polychrome_sprites.len(),
                )
            })?;
        self.prepare_texture_bind_groups(scene);

        let mut encoder =
            self.resources()
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("main_encoder"),
                });

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            crate::fast::rounded_clip::bind_unmasked(&mut pass, self.resources());

            let mut clip_depth = 0usize;
            let mut clip_bounds_stack: Vec<gpui::Bounds<gpui::ScaledPixels>> = Vec::new();
            for batch in scene.batches() {
                match batch {
                    PrimitiveBatch::RoundedClips(range) => {
                        if !use_backdrop {
                            continue;
                        }
                        drop(pass);
                        let resources = self.resources();
                        for boundary in &scene.rounded_clips[range] {
                            if !boundary.begin {
                                clip_depth -= 1;
                                clip_bounds_stack.pop();
                            }
                            resources.backdrop.as_ref().unwrap().encode_clip(
                                &resources.device,
                                &mut encoder,
                                boundary,
                                clip_depth,
                            );
                            if boundary.begin {
                                clip_depth += 1;
                                clip_bounds_stack.push(boundary.bounds);
                            }
                        }
                        pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("main_pass_after_clip"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: frame_view,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Load,
                                    store: wgpu::StoreOp::Store,
                                },
                                depth_slice: None,
                            })],
                            depth_stencil_attachment: None,
                            ..Default::default()
                        });
                        crate::fast::rounded_clip::bind_unmasked(&mut pass, self.resources());
                    }
                    PrimitiveBatch::BackdropBlurs(range) => {
                        if !use_backdrop {
                            continue;
                        }
                        drop(pass);
                        let resources = self.resources();
                        let backdrop = resources.backdrop.as_ref().expect("backdrop capability");
                        let source_clip = clip_bounds_stack
                            .iter()
                            .copied()
                            .reduce(|acc, bounds| acc.intersect(&bounds));
                        for blur in &scene.backdrop_blurs[range] {
                            let mask_info = match blur.mask_tile {
                                Some(tile) => match self.atlas.get_texture_info(tile.texture_id) {
                                    Some(info) => Some(info),
                                    None => continue,
                                },
                                None => None,
                            };
                            backdrop.encode(
                                &resources.device,
                                &mut encoder,
                                blur,
                                size,
                                source_clip,
                                (&resources.bind_group_layouts.fast_rounded_clip.unmasked, 0),
                                mask_info.as_ref().map(|info| &info.view),
                            );
                        }
                        pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("main_pass_after_backdrop"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: frame_view,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Load,
                                    store: wgpu::StoreOp::Store,
                                },
                                depth_slice: None,
                            })],
                            depth_stencil_attachment: None,
                            ..Default::default()
                        });
                        crate::fast::rounded_clip::bind_unmasked(&mut pass, self.resources());
                    }
                    PrimitiveBatch::Quads(range) => self.draw_instances(
                        &instance_bindings.quads,
                        &self.resources().pipelines.quads,
                        instance_range(range),
                        &mut pass,
                    ),
                    PrimitiveBatch::Shadows(range) => self.draw_instances(
                        &instance_bindings.shadows,
                        &self.resources().pipelines.shadows,
                        instance_range(range),
                        &mut pass,
                    ),
                    PrimitiveBatch::Paths(range) => {
                        let paths = &scene.paths[range];
                        if paths.is_empty() {
                            continue;
                        }

                        drop(pass);
                        let rasterized = self.draw_paths_to_intermediate(
                            &mut encoder,
                            paths,
                            &mut instance_offset,
                        )?;

                        pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some("main_pass_continued"),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: frame_view,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Load,
                                    store: wgpu::StoreOp::Store,
                                },
                                depth_slice: None,
                            })],
                            depth_stencil_attachment: None,
                            ..Default::default()
                        });
                        crate::fast::rounded_clip::bind_unmasked(&mut pass, self.resources());

                        if rasterized {
                            self.draw_paths_from_intermediate(
                                paths,
                                &mut instance_offset,
                                &mut pass,
                            )?;
                        }
                    }
                    PrimitiveBatch::Underlines(range) => self.draw_instances(
                        &instance_bindings.underlines,
                        &self.resources().pipelines.underlines,
                        instance_range(range),
                        &mut pass,
                    ),
                    PrimitiveBatch::MonochromeSprites { texture_id, range } => {
                        self.draw_sprites(
                            &instance_bindings.monochrome_sprites,
                            texture_id,
                            &self.resources().pipelines.mono_sprites,
                            instance_range(range),
                            &mut pass,
                        )?;
                    }
                    PrimitiveBatch::SubpixelSprites { texture_id, range } => {
                        let resources = self.resources();
                        self.draw_sprites(
                            &instance_bindings.subpixel_sprites,
                            texture_id,
                            resources
                                .pipelines
                                .subpixel_sprites
                                .as_ref()
                                .unwrap_or(&resources.pipelines.mono_sprites),
                            instance_range(range),
                            &mut pass,
                        )?;
                    }
                    PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                        self.draw_sprites(
                            &instance_bindings.polychrome_sprites,
                            texture_id,
                            &self.resources().pipelines.poly_sprites,
                            instance_range(range),
                            &mut pass,
                        )?;
                    }
                    // Surfaces are macOS-only for video playback and are not
                    // implemented by the WGPU renderer.
                    PrimitiveBatch::Surfaces(_surfaces) => {}
                }
            }
        }

        match present {
            crate::fast::frame::PresentTarget::Backdrop {
                target_view,
                apply_display_trc,
                ..
            } => {
                let resources = self.resources();
                resources
                    .backdrop
                    .as_ref()
                    .expect("backdrop capability")
                    .present(
                        &resources.device,
                        &mut encoder,
                        resources.display_color.bind_group(apply_display_trc),
                        target_view,
                    );
            }
            crate::fast::frame::PresentTarget::DisplayColor { target_view } => {
                let resources = self.resources();
                resources
                    .display_color
                    .present(&resources.device, &mut encoder, target_view);
            }
            crate::fast::frame::PresentTarget::Direct => {}
        }
        let submission = self
            .resources()
            .queue
            .submit(std::iter::once(encoder.finish()));
        Ok(submission)
    }
}
