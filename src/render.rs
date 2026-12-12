//! Presents NV12 pictures with OpenGL: the planes are uploaded as R8 / RG8
//! textures and converted to RGB in a fragment shader. If the shader path is not
//! available, pictures are converted on the CPU into an egui texture instead.

use std::sync::{Arc, Mutex, MutexGuard};

use eframe::egui::{self, Color32, ColorImage, Rect};
use eframe::egui_glow::{self, ShaderVersion};
use eframe::glow::{self, HasContext};

use crate::decoder::{ColorSpace, Matrix, Picture};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Column-major YUV → RGB matrix and the offsets to subtract first.
fn yuv_to_rgb(c: ColorSpace) -> ([f32; 9], [f32; 3]) {
    let (kr, kb) = match c.matrix {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt709 => (0.2126, 0.0722),
        Matrix::Bt2020 => (0.2627, 0.0593),
    };
    let kg = 1.0 - kr - kb;
    let (ys, cs, y0) = if c.full_range { (1.0, 1.0, 0.0) } else { (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0) };
    let r_cr = 2.0 * (1.0 - kr);
    let b_cb = 2.0 * (1.0 - kb);
    let g_cb = -2.0 * kb * (1.0 - kb) / kg;
    let g_cr = -2.0 * kr * (1.0 - kr) / kg;
    (
        [ys, ys, ys, 0.0, g_cb * cs, b_cb * cs, r_cr * cs, g_cr * cs, 0.0],
        [y0, 128.0 / 255.0, 128.0 / 255.0],
    )
}

/// CPU fallback: NV12 → RGBA.
pub fn to_color_image(p: &Picture) -> ColorImage {
    let (m, off) = yuv_to_rgb(p.color);
    let (cw, _) = p.chroma_size();
    let mut px = Vec::with_capacity(p.width * p.height);
    for row in 0..p.height {
        let yr = &p.y[row * p.width..(row + 1) * p.width];
        let cr = &p.uv[(row / 2) * cw * 2..];
        for (x, &yv) in yr.iter().enumerate() {
            let y = yv as f32 / 255.0 - off[0];
            let u = cr[(x / 2) * 2] as f32 / 255.0 - off[1];
            let v = cr[(x / 2) * 2 + 1] as f32 / 255.0 - off[2];
            let ch = |i: usize| ((m[i] * y + m[3 + i] * u + m[6 + i] * v).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            px.push(Color32::from_rgb(ch(0), ch(1), ch(2)));
        }
    }
    ColorImage::new([p.width, p.height], px)
}

struct Program {
    program: glow::Program,
    vao: glow::VertexArray,
    u_y: Option<glow::UniformLocation>,
    u_uv: Option<glow::UniformLocation>,
    u_mat: Option<glow::UniformLocation>,
    u_off: Option<glow::UniformLocation>,
    u_alpha: Option<glow::UniformLocation>,
}

impl Program {
    unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let version = ShaderVersion::get(gl);
            if !matches!(version, ShaderVersion::Gl140 | ShaderVersion::Es300) {
                return Err(format!("unsupported GLSL {version:?}"));
            }
            let header = match version {
                ShaderVersion::Es300 => "#version 300 es\nprecision highp float;\n",
                _ => "#version 140\n",
            };
            let vs = format!(
                "{header}in vec2 a_pos;\nin vec2 a_tc;\nout vec2 v_tc;\n\
                 void main() {{ gl_Position = vec4(a_pos, 0.0, 1.0); v_tc = a_tc; }}\n"
            );
            let fs = format!(
                "{header}uniform sampler2D u_y;\nuniform sampler2D u_uv;\nuniform mat3 u_mat;\n\
                 uniform vec3 u_off;\nuniform float u_alpha;\nin vec2 v_tc;\nout vec4 f_color;\n\
                 void main() {{\n\
                   vec3 yuv = vec3(texture(u_y, v_tc).r, texture(u_uv, v_tc).rg) - u_off;\n\
                   vec3 rgb = clamp(u_mat * yuv, 0.0, 1.0);\n\
                   f_color = vec4(rgb * u_alpha, u_alpha);\n\
                 }}\n"
            );
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
                let sh = gl.create_shader(kind)?;
                gl.shader_source(sh, &src);
                gl.compile_shader(sh);
                if !gl.get_shader_compile_status(sh) {
                    return Err(gl.get_shader_info_log(sh));
                }
                gl.attach_shader(program, sh);
                shaders.push(sh);
            }
            gl.bind_attrib_location(program, 0, "a_pos");
            gl.bind_attrib_location(program, 1, "a_tc");
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            for sh in shaders {
                gl.detach_shader(program, sh);
                gl.delete_shader(sh);
            }

            // A quad over the whole viewport (egui sets it to the callback rect).
            #[rustfmt::skip]
            let quad: [f32; 16] = [
                -1.0,  1.0, 0.0, 0.0,
                 1.0,  1.0, 1.0, 0.0,
                -1.0, -1.0, 0.0, 1.0,
                 1.0, -1.0, 1.0, 1.0,
            ];
            let bytes: Vec<u8> = quad.iter().flat_map(|v| v.to_ne_bytes()).collect();
            let vao = gl.create_vertex_array()?;
            let vbo = gl.create_buffer()?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 16, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, 16, 8);
            gl.bind_vertex_array(None);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            let err = gl.get_error();
            if err != glow::NO_ERROR {
                return Err(format!("GL error 0x{err:X} while creating the video shader"));
            }
            Ok(Self {
                u_y: gl.get_uniform_location(program, "u_y"),
                u_uv: gl.get_uniform_location(program, "u_uv"),
                u_mat: gl.get_uniform_location(program, "u_mat"),
                u_off: gl.get_uniform_location(program, "u_off"),
                u_alpha: gl.get_uniform_location(program, "u_alpha"),
                program,
                vao,
            })
        }
    }
}

/// GL state shared by all videos; created on first paint.
#[derive(Default)]
pub struct Gpu {
    program: Option<Result<Program, String>>,
}

impl Gpu {
    /// The shader path failed: show pictures through egui textures instead.
    pub fn failed(&self) -> bool {
        matches!(self.program, Some(Err(_)))
    }
}

struct Planes {
    y: glow::Texture,
    uv: glow::Texture,
    size: (usize, usize),
    color: ColorSpace,
    valid: bool,
}

/// GPU-side picture of one slot, shared between the UI thread and the paint callback.
#[derive(Default)]
pub struct Surface {
    pending: Option<Arc<Picture>>,
    planes: Option<Planes>,
    has_picture: bool,
}

impl Surface {
    pub fn set(&mut self, picture: Arc<Picture>) {
        self.pending = Some(picture);
        self.has_picture = true;
    }

    /// Forgets the picture (textures are kept for reuse).
    pub fn reset(&mut self) {
        self.pending = None;
        self.has_picture = false;
        if let Some(p) = &mut self.planes {
            p.valid = false;
        }
    }

    pub fn has_picture(&self) -> bool {
        self.has_picture
    }

    unsafe fn upload(&mut self, gl: &glow::Context) -> Result<(), String> {
        let Some(pic) = self.pending.take() else { return Ok(()) };
        dlog!("gl upload {}x{}", pic.width, pic.height);
        unsafe {
            if self.planes.is_none() {
                let tex = || -> Result<glow::Texture, String> {
                    let t = gl.create_texture()?;
                    gl.bind_texture(glow::TEXTURE_2D, Some(t));
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                    Ok(t)
                };
                let (y, uv) = (tex()?, tex()?);
                self.planes = Some(Planes { y, uv, size: (0, 0), color: pic.color, valid: false });
            }
            let planes = self.planes.as_mut().unwrap();
            let realloc = planes.size != (pic.width, pic.height);
            let (cw, ch) = pic.chroma_size();
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.pixel_store_i32(glow::UNPACK_ROW_LENGTH, 0);
            for (tex, w, h, internal, format, data) in [
                (planes.y, pic.width, pic.height, glow::R8, glow::RED, &pic.y),
                (planes.uv, cw, ch, glow::RG8, glow::RG, &pic.uv),
            ] {
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                let data = glow::PixelUnpackData::Slice(Some(data.as_slice()));
                if realloc {
                    gl.tex_image_2d(glow::TEXTURE_2D, 0, internal as i32, w as i32, h as i32, 0, format, glow::UNSIGNED_BYTE, data);
                } else {
                    gl.tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, w as i32, h as i32, format, glow::UNSIGNED_BYTE, data);
                }
                gl.generate_mipmap(glow::TEXTURE_2D);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            planes.size = (pic.width, pic.height);
            planes.color = pic.color;
            planes.valid = true;
            let err = gl.get_error();
            if err != glow::NO_ERROR {
                return Err(format!("GL error 0x{err:X} while uploading a frame"));
            }
        }
        Ok(())
    }

    unsafe fn draw(&self, gl: &glow::Context, prog: &Program, alpha: f32) {
        let Some(planes) = self.planes.as_ref().filter(|p| p.valid) else { return };
        let (m, off) = yuv_to_rgb(planes.color);
        unsafe {
            gl.use_program(Some(prog.program));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(planes.uv));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(planes.y));
            gl.uniform_1_i32(prog.u_y.as_ref(), 0);
            gl.uniform_1_i32(prog.u_uv.as_ref(), 1);
            gl.uniform_matrix_3_f32_slice(prog.u_mat.as_ref(), false, &m);
            gl.uniform_3_f32(prog.u_off.as_ref(), off[0], off[1], off[2]);
            gl.uniform_1_f32(prog.u_alpha.as_ref(), alpha);
            gl.bind_vertex_array(Some(prog.vao));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
}

/// Paint callback drawing `surface` into `rect` with the given opacity.
pub fn paint(rect: Rect, surface: Arc<Mutex<Surface>>, gpu: Arc<Mutex<Gpu>>, alpha: f32) -> egui::PaintCallback {
    let callback = egui_glow::CallbackFn::new(move |_info, painter| {
        let gl = painter.gl();
        let mut gpu = lock(&gpu);
        if gpu.program.is_none() {
            gpu.program = Some(unsafe { Program::new(gl) });
        }
        let Some(Ok(program)) = &gpu.program else { return };
        let mut s = lock(&surface);
        let uploaded = unsafe { s.upload(gl) };
        match uploaded {
            Ok(()) => unsafe { s.draw(gl, program, alpha) },
            // Treat upload failures like a missing shader path.
            Err(e) => gpu.program = Some(Err(e)),
        }
    });
    egui::PaintCallback { rect, callback: Arc::new(callback) }
}
