//! Render the full electronics application UI to PNG without opening a window.
//!
//! Run after building the application:
//! `cargo run -p wcad-app --example eda_preview -- .scratch --ai --mobile`
//!
//! The default screenshots are `eda-schematic.png` and `eda-pcb.png`. Optional flags
//! add `eda-ai.png` and `eda-mobile.png`. `WGPU_BACKEND` may select a native backend.

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    if let Err(error) = native::run() {
        eprintln!("eda_preview: {error}");
        std::process::exit(1);
    }
}

#[cfg(target_arch = "wasm32")]
fn main() {
    panic!("eda_preview is a native headless screenshot tool");
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::path::{Path, PathBuf};

    use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor, wgpu};
    use wcad_app::{WebCadApp, egui, platform::MemStore};

    pub fn run() -> Result<(), String> {
        let args: Vec<_> = std::env::args().skip(1).collect();
        if args.iter().any(|arg| arg == "--help" || arg == "-h") {
            println!("Usage: eda_preview [output-directory] [--ai] [--mobile]");
            return Ok(());
        }
        for arg in &args {
            if arg.starts_with('-') && !matches!(arg.as_str(), "--ai" | "--mobile") {
                return Err(format!("unknown option {arg}"));
            }
        }
        let directories: Vec<_> = args.iter().filter(|arg| !arg.starts_with('-')).collect();
        if directories.len() > 1 {
            return Err("expected at most one output directory".into());
        }
        let out_dir = directories.first().map_or_else(
            || PathBuf::from(".scratch"),
            |path| PathBuf::from(path.as_str()),
        );
        std::fs::create_dir_all(&out_dir)
            .map_err(|error| format!("create {}: {error}", out_dir.display()))?;

        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle_from_env();
        if std::env::var_os("WGPU_BACKEND").is_none() {
            descriptor.backends = wgpu::Backends::PRIMARY;
        }
        let instance = wgpu::Instance::new(descriptor);
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|error| format!("request GPU adapter: {error}"))?;
        let info = adapter.get_info();
        println!("adapter: {} ({:?})", info.name, info.backend);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("EDA preview"),
            required_limits:
                wgpu::Limits::downlevel_webgl2_defaults().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|error| format!("request GPU device: {error}"))?;

        let mut scenes = vec![
            ("eda-schematic.png", "schematic", [1440, 900], false),
            ("eda-pcb.png", "pcb", [1440, 900], false),
        ];
        if args.iter().any(|arg| arg == "--ai") {
            scenes.push(("eda-ai.png", "pcb", [1440, 900], true));
        }
        if args.iter().any(|arg| arg == "--mobile") {
            scenes.push(("eda-mobile.png", "pcb", [430, 932], false));
        }
        for (name, workspace, size, ai) in scenes {
            render_scene(&device, &queue, workspace, size, ai, &out_dir.join(name))?;
        }
        Ok(())
    }

    fn render_scene(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        workspace: &str,
        [width, height]: [u32; 2],
        ai: bool,
        path: &Path,
    ) -> Result<(), String> {
        let context = egui::Context::default();
        wcad_app::fonts::install(&context);
        let mut app = WebCadApp::with_store(Box::<MemStore>::default());
        app.apply_startup_query(&format!("eda_demo&ws={workspace}&lang=zh&theme=dark"));
        if ai {
            app.ed.run_command("AIWORKSPACE");
        }
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("EDA preview output"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut renderer = Renderer::new(device, format, RendererOptions::PREDICTABLE);

        // Let first-frame panel sizing, font atlas updates, and auto-fit settle. Keep all
        // texture deltas: the GPU-free test harness intentionally drops them and cannot
        // provide a complete atlas for real screenshots.
        for frame in 0..16 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width as f32, height as f32),
                )),
                time: Some(frame as f64 / 60.0),
                ..Default::default()
            };
            let mut output = context.run_ui(input, |ui| app.frame_ui(ui));
            for (id, deltas) in &output.textures_delta.set {
                for delta in deltas {
                    renderer.update_texture(device, queue, *id, delta);
                }
            }
            let jobs = context.tessellate(output.shapes, output.pixels_per_point);
            let screen = ScreenDescriptor {
                size_in_pixels: [width, height],
                pixels_per_point: output.pixels_per_point,
            };
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("EDA UI frame"),
            });
            let callbacks = renderer.update_buffers(device, queue, &mut encoder, &jobs, &screen);
            {
                let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("EDA UI"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                renderer.render(&mut render_pass.forget_lifetime(), &jobs, &screen);
            }
            queue.submit(callbacks.into_iter().chain([encoder.finish()]));
            for id in &output.textures_delta.free {
                renderer.free_texture(id);
            }
            output.textures_delta.clear();
        }
        let rgba = read_texture(device, queue, &texture, width, height)?;
        write_png(path, width, height, &rgba)?;
        println!("wrote {} ({width} × {height})", path.display());
        Ok(())
    }

    fn read_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        let row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
            * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("EDA screenshot readback"),
            size: (row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("EDA screenshot copy"),
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let (sender, receiver) = std::sync::mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                let _ = sender.send(result);
            });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|error| format!("GPU poll: {error}"))?;
        receiver
            .recv()
            .map_err(|error| format!("readback callback: {error}"))?
            .map_err(|error| format!("map screenshot: {error}"))?;
        let mapped = readback
            .slice(..)
            .get_mapped_range()
            .map_err(|error| format!("read screenshot bytes: {error:?}"))?;
        let mut pixels = Vec::with_capacity((width * height * 4) as usize);
        for line in mapped.chunks_exact(row as usize).take(height as usize) {
            pixels.extend_from_slice(&line[..width as usize * 4]);
        }
        drop(mapped);
        readback.unmap();
        Ok(pixels)
    }

    /// Minimal RGBA8 PNG encoder, shared in approach with wcad-render's headless example.
    fn write_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), String> {
        let mut raw = Vec::with_capacity((width * 4 + 1) as usize * height as usize);
        for row in rgba.chunks_exact(width as usize * 4) {
            raw.push(0); // PNG filter: none.
            raw.extend_from_slice(row);
        }
        let mut header = Vec::with_capacity(13);
        header.extend_from_slice(&width.to_be_bytes());
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        for (kind, data) in [
            (b"IHDR", header),
            (b"IDAT", miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6)),
            (b"IEND", Vec::new()),
        ] {
            png.extend_from_slice(&(data.len() as u32).to_be_bytes());
            let start = png.len();
            png.extend_from_slice(kind);
            png.extend_from_slice(&data);
            let checksum = crc32(&png[start..]);
            png.extend_from_slice(&checksum.to_be_bytes());
        }
        std::fs::write(path, png).map_err(|error| format!("write {}: {error}", path.display()))
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0_u32;
        for &byte in bytes {
            crc ^= byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 == 0 {
                    crc >> 1
                } else {
                    (crc >> 1) ^ 0xedb8_8320
                };
            }
        }
        !crc
    }
}
