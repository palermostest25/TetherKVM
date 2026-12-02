//! GPU setup and video rendering (wgpu), plus egui painting.

use std::sync::Arc;

use kvm_core::coords::Rect;
use kvm_video::{GpuFormat, VideoFrame};
use wgpu::util::DeviceExt;
use winit::window::Window;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ConvUniform {
    format: u32,
    bt709: u32,
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct DispUniform {
    rect: [f32; 4],
    adjust: [f32; 4],
}

/// Colour adjustments applied in the display shader.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Adjust {
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub gamma: f32,
}

struct VideoTextures {
    width: u32,
    height: u32,
    format: GpuFormat,
    src0: Option<wgpu::Texture>,
    src1: Option<wgpu::Texture>,
    rgba: wgpu::Texture,
    conv_bind: Option<wgpu::BindGroup>,
    disp_bind_linear: wgpu::BindGroup,
    disp_bind_nearest: wgpu::BindGroup,
}

pub struct Gfx {
    pub surface: wgpu::Surface<'static>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    pub adapter_info: wgpu::AdapterInfo,
    pub egui: egui_wgpu::Renderer,
    conv_pipeline: wgpu::RenderPipeline,
    disp_pipeline: wgpu::RenderPipeline,
    conv_layout: wgpu::BindGroupLayout,
    disp_layout: wgpu::BindGroupLayout,
    conv_uniform: wgpu::Buffer,
    disp_uniform: wgpu::Buffer,
    sampler_linear: wgpu::Sampler,
    sampler_nearest: wgpu::Sampler,
    video: Option<VideoTextures>,
    /// A frame was uploaded but not converted yet.
    pending_convert: bool,
    pub present_mode: wgpu::PresentMode,
}

pub enum FrameOutcome {
    Presented,
    /// Surface needed reconfiguration; try again.
    Retry,
    Skipped,
}

impl Gfx {
    pub fn new(window: Arc<Window>) -> Result<Self, String> {
        let size = window.inner_size();
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        // Prefer the native API on each platform; GL is a fallback for old
        // Linux machines without Vulkan.
        if std::env::var_os("WGPU_BACKEND").is_none() {
            desc.backends = wgpu::Backends::PRIMARY | wgpu::Backends::GL;
        }
        let instance = wgpu::Instance::new(desc);
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| format!("cannot create surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|e| format!("no suitable graphics adapter: {e}"))?;
        let adapter_info = adapter.get_info();
        log::info!(
            "GPU: {} ({:?}, {:?})",
            adapter_info.name,
            adapter_info.backend,
            adapter_info.device_type
        );
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("tetherkvm"),
            required_features: wgpu::Features::empty(),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|e| format!("cannot open graphics device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        // egui expects a non-sRGB target (it outputs gamma-space colours).
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.is_srgb())
            .unwrap_or(caps.formats[0]);
        // Mailbox gives the lowest latency without tearing; FIFO is the
        // universal fallback.
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };
        let alpha_mode = caps.alpha_modes[0];
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode,
            desired_maximum_frame_latency: 1,
            alpha_mode,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        surface.configure(&device, &config);

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("video"),
            source: wgpu::ShaderSource::Wgsl(include_str!("video.wgsl").into()),
        });
        let tex_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let uniform_entry = wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let conv_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("conv"),
            entries: &[uniform_entry, tex_entry(1), tex_entry(2)],
        });
        let disp_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("disp"),
            entries: &[
                uniform_entry,
                tex_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline =
            |label, layout: &wgpu::BindGroupLayout, vs, fs, target: wgpu::TextureFormat, topo| {
                let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(label),
                    bind_group_layouts: &[Some(layout)],
                    immediate_size: 0,
                });
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(&pl),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some(vs),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some(fs),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: target,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: topo,
                        ..Default::default()
                    },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    multiview_mask: None,
                    cache: None,
                })
            };
        let conv_pipeline = pipeline(
            "convert",
            &conv_layout,
            "vs_full",
            "fs_convert",
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::PrimitiveTopology::TriangleList,
        );
        let disp_pipeline = pipeline(
            "display",
            &disp_layout,
            "vs_quad",
            "fs_display",
            format,
            wgpu::PrimitiveTopology::TriangleStrip,
        );
        let conv_uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("conv"),
            contents: bytemuck::bytes_of(&ConvUniform {
                format: 0,
                bt709: 0,
                width: 0,
                height: 0,
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let disp_uniform = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("disp"),
            contents: bytemuck::bytes_of(&DispUniform {
                rect: [0.0; 4],
                adjust: [0.0, 1.0, 1.0, 1.0],
            }),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("video"),
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        let sampler_linear = sampler(wgpu::FilterMode::Linear);
        let sampler_nearest = sampler(wgpu::FilterMode::Nearest);
        let egui = egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());

        Ok(Self {
            surface,
            device,
            queue,
            config,
            adapter_info,
            egui,
            conv_pipeline,
            disp_pipeline,
            conv_layout,
            disp_layout,
            conv_uniform,
            disp_uniform,
            sampler_linear,
            sampler_nearest,
            video: None,
            pending_convert: false,
            present_mode,
        })
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        if w == 0 || h == 0 {
            return;
        }
        self.config.width = w;
        self.config.height = h;
        self.surface.configure(&self.device, &self.config);
    }

    pub fn has_video(&self) -> bool {
        self.video.is_some()
    }

    pub fn clear_video(&mut self) {
        self.video = None;
    }

    fn texture(
        &self,
        label: &str,
        w: u32,
        h: u32,
        format: wgpu::TextureFormat,
        render: bool,
    ) -> wgpu::Texture {
        let mut usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        if render {
            usage |= wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        }
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }

    fn ensure_textures(&mut self, f: &VideoFrame) {
        if let Some(v) = &self.video {
            if v.width == f.width && v.height == f.height && v.format == f.format {
                return;
            }
        }
        let (w, h) = (f.width, f.height);
        let rgba = self.texture("video-rgba", w, h, wgpu::TextureFormat::Rgba8Unorm, true);
        let (src0, src1) = match f.format {
            GpuFormat::Rgba => (None, None),
            GpuFormat::Yuyv | GpuFormat::Uyvy => (
                Some(self.texture(
                    "video-packed",
                    w.div_ceil(2),
                    h,
                    wgpu::TextureFormat::Rgba8Unorm,
                    false,
                )),
                None,
            ),
            GpuFormat::Nv12 => (
                Some(self.texture("video-y", w, h, wgpu::TextureFormat::R8Unorm, false)),
                Some(self.texture(
                    "video-uv",
                    w.div_ceil(2),
                    h.div_ceil(2),
                    wgpu::TextureFormat::Rg8Unorm,
                    false,
                )),
            ),
        };
        let view = |t: &wgpu::Texture| t.create_view(&wgpu::TextureViewDescriptor::default());
        let conv_bind = src0.as_ref().map(|s0| {
            let v0 = view(s0);
            // NV12 needs two planes; packed formats bind the same texture twice.
            let v1 = src1.as_ref().map(view).unwrap_or_else(|| view(s0));
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("conv"),
                layout: &self.conv_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.conv_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&v0),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&v1),
                    },
                ],
            })
        });
        let rgba_view = view(&rgba);
        let disp_bind = |s: &wgpu::Sampler| {
            self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("disp"),
                layout: &self.disp_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.disp_uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&rgba_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(s),
                    },
                ],
            })
        };
        let disp_bind_linear = disp_bind(&self.sampler_linear);
        let disp_bind_nearest = disp_bind(&self.sampler_nearest);
        self.video = Some(VideoTextures {
            width: w,
            height: h,
            format: f.format,
            src0,
            src1,
            rgba,
            conv_bind,
            disp_bind_linear,
            disp_bind_nearest,
        });
    }

    fn write(&self, tex: &wgpu::Texture, data: &[u8], bytes_per_row: u32, w: u32, h: u32) {
        let needed = bytes_per_row as usize * h as usize;
        if data.len() < needed {
            log::debug!("short frame ({} < {needed}), skipped", data.len());
            return;
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &data[..needed],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
    }

    /// Upload a frame. Returns false if it was malformed.
    pub fn upload(&mut self, f: &VideoFrame) -> bool {
        self.ensure_textures(f);
        let v = self.video.as_ref().expect("textures");
        let (w, h) = (f.width, f.height);
        match f.format {
            GpuFormat::Rgba => {
                if f.data.len() < (w * h * 4) as usize {
                    return false;
                }
                self.write(&v.rgba, &f.data, w * 4, w, h);
            }
            GpuFormat::Yuyv | GpuFormat::Uyvy => {
                let Some(t) = &v.src0 else { return false };
                self.write(t, &f.data, w * 2, w.div_ceil(2), h);
                self.pending_convert = true;
            }
            GpuFormat::Nv12 => {
                let (Some(y), Some(uv)) = (&v.src0, &v.src1) else {
                    return false;
                };
                let luma = (w * h) as usize;
                let cw = w.div_ceil(2);
                let ch = h.div_ceil(2);
                if f.data.len() < luma + (cw * 2 * ch) as usize {
                    return false;
                }
                self.write(y, &f.data[..luma], w, w, h);
                self.write(uv, &f.data[luma..], cw * 2, cw, ch);
                self.pending_convert = true;
            }
        }
        if self.pending_convert {
            let u = ConvUniform {
                format: match f.format {
                    GpuFormat::Yuyv => 1,
                    GpuFormat::Uyvy => 2,
                    GpuFormat::Nv12 => 3,
                    GpuFormat::Rgba => 0,
                },
                bt709: f.bt709 as u32,
                width: w,
                height: h,
            };
            self.queue
                .write_buffer(&self.conv_uniform, 0, bytemuck::bytes_of(&u));
        }
        true
    }

    /// Render one frame: video into `video_rect` (physical pixels, clipped
    /// to `clip`), then the egui overlay.
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        video_rect: Option<(Rect, Rect)>,
        smooth: bool,
        adjust: Adjust,
        background: [f64; 3],
        paint_jobs: &[egui::ClippedPrimitive],
        mut textures: egui::TexturesDelta,
        pixels_per_point: f32,
    ) -> FrameOutcome {
        // Texture uploads do not depend on the surface; apply them first so
        // a skipped frame never loses font/atlas updates.
        for (id, deltas) in &textures.set {
            for delta in deltas {
                self.egui
                    .update_texture(&self.device, &self.queue, *id, delta);
            }
        }
        textures.set.clear();
        let free: Vec<egui::TextureId> = textures.free.drain().collect();
        let outcome = self.render_inner(
            video_rect,
            smooth,
            adjust,
            background,
            paint_jobs,
            pixels_per_point,
        );
        for id in &free {
            self.egui.free_texture(id);
        }
        outcome
    }

    fn render_inner(
        &mut self,
        video_rect: Option<(Rect, Rect)>,
        smooth: bool,
        adjust: Adjust,
        background: [f64; 3],
        paint_jobs: &[egui::ClippedPrimitive],
        pixels_per_point: f32,
    ) -> FrameOutcome {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(f)
            | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.config);
                return FrameOutcome::Retry;
            }
            other => {
                log::debug!(
                    "surface not available: {:?}",
                    std::mem::discriminant(&other)
                );
                return FrameOutcome::Skipped;
            }
        };
        let target = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });

        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point,
        };
        let extra =
            self.egui
                .update_buffers(&self.device, &self.queue, &mut enc, paint_jobs, &screen);

        // YUV -> RGBA conversion at native resolution.
        if self.pending_convert {
            if let Some(v) = &self.video {
                if let Some(bind) = &v.conv_bind {
                    let view = v.rgba.create_view(&wgpu::TextureViewDescriptor::default());
                    let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("convert"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        timestamp_writes: None,
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_pipeline(&self.conv_pipeline);
                    pass.set_bind_group(0, bind, &[]);
                    pass.draw(0..3, 0..1);
                }
            }
            self.pending_convert = false;
        }

        if let (Some((rect, _)), Some(_)) = (video_rect, &self.video) {
            let (sw, sh) = (self.config.width as f64, self.config.height as f64);
            let u = DispUniform {
                rect: [
                    (rect.x / sw * 2.0 - 1.0) as f32,
                    (1.0 - rect.y / sh * 2.0) as f32,
                    ((rect.x + rect.w) / sw * 2.0 - 1.0) as f32,
                    (1.0 - (rect.y + rect.h) / sh * 2.0) as f32,
                ],
                adjust: [
                    adjust.brightness,
                    adjust.contrast,
                    adjust.saturation,
                    adjust.gamma,
                ],
            };
            self.queue
                .write_buffer(&self.disp_uniform, 0, bytemuck::bytes_of(&u));
        }

        {
            let bg = wgpu::Color {
                r: background[0],
                g: background[1],
                b: background[2],
                a: 1.0,
            };
            let mut pass = enc
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("main"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(bg),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            if let (Some((_, clip)), Some(v)) = (video_rect, &self.video) {
                let x0 = clip.x.max(0.0).floor() as u32;
                let y0 = clip.y.max(0.0).floor() as u32;
                let x1 = ((clip.x + clip.w).ceil() as u32).min(self.config.width);
                let y1 = ((clip.y + clip.h).ceil() as u32).min(self.config.height);
                if x1 > x0 && y1 > y0 {
                    pass.set_scissor_rect(x0, y0, x1 - x0, y1 - y0);
                    pass.set_pipeline(&self.disp_pipeline);
                    pass.set_bind_group(
                        0,
                        if smooth {
                            &v.disp_bind_linear
                        } else {
                            &v.disp_bind_nearest
                        },
                        &[],
                    );
                    pass.draw(0..4, 0..1);
                    pass.set_scissor_rect(0, 0, self.config.width, self.config.height);
                }
            }
            self.egui.render(&mut pass, paint_jobs, &screen);
        }
        let mut cmds: Vec<wgpu::CommandBuffer> = extra;
        cmds.push(enc.finish());
        self.queue.submit(cmds);
        self.queue.present(frame);
        FrameOutcome::Presented
    }

    /// Read back the RGBA video texture (for screenshots of the exact
    /// displayed frame including YUV conversion).
    #[allow(dead_code)]
    pub fn video_size(&self) -> Option<(u32, u32)> {
        self.video.as_ref().map(|v| (v.width, v.height))
    }
}
