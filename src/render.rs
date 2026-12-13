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
    let step = p.chroma_step();
    let mut px = Vec::with_capacity(p.width * p.height);
    for row in 0..p.height {
        let yr = &p.y[row * p.width..(row + 1) * p.width];
        let cr = &p.uv[(row / step) * cw * 2..];
        for (x, &yv) in yr.iter().enumerate() {
            let y = yv as f32 / 255.0 - off[0];
            let u = cr[(x / step) * 2] as f32 / 255.0 - off[1];
            let v = cr[(x / step) * 2 + 1] as f32 / 255.0 - off[2];
            let ch = |i: usize| ((m[i] * y + m[3 + i] * u + m[6 + i] * v).clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
            px.push(Color32::from_rgb(ch(0), ch(1), ch(2)));
        }
    }
    ColorImage::new([p.width, p.height], px)
}

/// How pictures are shown: mirrored left to right, in shades of grey. Only on screen.
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Look {
    pub flip: bool,
    pub gray: bool,
}

/// The fragment shader of one picture: NV12 to RGB, faded by `u_alpha` (premultiplied),
/// mirrored by `u_flip` and turned grey by `u_gray` (0 or 1). The drawn rect is the part of the
/// picture on screen: `u_map` places it in the picture, tc = v_tc * map.xy + map.zw.
const SINGLE_FS: &str = "uniform sampler2D u_y;\nuniform sampler2D u_uv;\nuniform mat3 u_mat;\n\
uniform vec3 u_off;\nuniform float u_alpha;\nuniform float u_flip;\nuniform float u_gray;\nuniform vec4 u_map;\nin vec2 v_tc;\nout vec4 f_color;\n\
void main() {\n\
  vec2 tc = v_tc * u_map.xy + u_map.zw;\n\
  tc.x = mix(tc.x, 1.0 - tc.x, u_flip);\n\
  vec3 yuv = vec3(texture(u_y, tc).r, texture(u_uv, tc).rg) - u_off;\n\
  vec3 rgb = clamp(u_mat * yuv, 0.0, 1.0);\n\
  rgb = mix(rgb, vec3(dot(rgb, vec3(0.2126, 0.7152, 0.0722))), u_gray);\n\
  f_color = vec4(rgb * u_alpha, u_alpha);\n\
}\n";

/// Two pictures at once. Mode 0: how much they differ (times `u_gain`). Mode 1: the second
/// as a ghost over the first, faded by `u_alpha` and tinted where it differs from it.
/// `u_map*` place each picture in the drawn rect: tc = v_tc * map.xy + map.zw.
const PAIR_FS: &str = "uniform sampler2D u_y0;\nuniform sampler2D u_uv0;\nuniform sampler2D u_y1;\nuniform sampler2D u_uv1;\n\
uniform mat3 u_mat0;\nuniform mat3 u_mat1;\nuniform vec3 u_off0;\nuniform vec3 u_off1;\n\
uniform vec4 u_map0;\nuniform vec4 u_map1;\nuniform int u_mode;\nuniform float u_gain;\n\
uniform vec3 u_tint;\nuniform float u_alpha;\nuniform float u_flip;\nuniform float u_gray;\nin vec2 v_tc;\nout vec4 f_color;\n\
float inside(vec2 t) { return step(0.0, t.x) * step(t.x, 1.0) * step(0.0, t.y) * step(t.y, 1.0); }\n\
vec3 grey(vec3 c) { return mix(c, vec3(dot(c, vec3(0.2126, 0.7152, 0.0722))), u_gray); }\n\
void main() {\n\
  vec2 t0 = v_tc * u_map0.xy + u_map0.zw;\n\
  vec2 t1 = v_tc * u_map1.xy + u_map1.zw;\n\
  t0.x = mix(t0.x, 1.0 - t0.x, u_flip);\n\
  t1.x = mix(t1.x, 1.0 - t1.x, u_flip);\n\
  vec3 a = grey(clamp(u_mat0 * (vec3(texture(u_y0, t0).r, texture(u_uv0, t0).rg) - u_off0), 0.0, 1.0)) * inside(t0);\n\
  vec3 b = grey(clamp(u_mat1 * (vec3(texture(u_y1, t1).r, texture(u_uv1, t1).rg) - u_off1), 0.0, 1.0)) * inside(t1);\n\
  if (u_mode == 0) {\n\
    f_color = vec4(clamp(abs(a - b) * u_gain, 0.0, 1.0), 1.0);\n\
  } else {\n\
    float d = clamp(length(a - b) * 3.0, 0.0, 1.0);\n\
    float l = dot(b, vec3(0.299, 0.587, 0.114));\n\
    vec3 c = mix(b, u_tint * (0.35 + l), 0.7 * d);\n\
    f_color = vec4(c * u_alpha, u_alpha);\n\
  }\n\
}\n";

struct Program {
    program: glow::Program,
    vao: glow::VertexArray,
    uniforms: std::collections::HashMap<&'static str, glow::UniformLocation>,
}

impl Program {
    unsafe fn new(gl: &glow::Context, fs_body: &str, uniforms: &[&'static str]) -> Result<Self, String> {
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
            let fs = format!("{header}{fs_body}");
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
            let uniforms = uniforms.iter().filter_map(|&n| gl.get_uniform_location(program, n).map(|l| (n, l))).collect();
            Ok(Self { program, vao, uniforms })
        }
    }

    fn u(&self, name: &str) -> Option<&glow::UniformLocation> {
        self.uniforms.get(name)
    }

    unsafe fn draw_quad(&self, gl: &glow::Context) {
        unsafe {
            gl.bind_vertex_array(Some(self.vao));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
            for unit in [glow::TEXTURE3, glow::TEXTURE2, glow::TEXTURE1, glow::TEXTURE0] {
                gl.active_texture(unit);
                gl.bind_texture(glow::TEXTURE_2D, None);
            }
        }
    }
}

/// GL state shared by all videos; created on first paint.
#[derive(Default)]
pub struct Gpu {
    program: Option<Result<Program, String>>,
    /// For the difference and the ghosts; None when it failed (those are then left out).
    pair: Option<Option<Program>>,
}

impl Gpu {
    /// The shader path failed: show pictures through egui textures instead.
    pub fn failed(&self) -> bool {
        matches!(self.program, Some(Err(_)))
    }

    fn program(&mut self, gl: &glow::Context) -> Option<&Program> {
        if self.program.is_none() {
            self.program = Some(unsafe { Program::new(gl, SINGLE_FS, &["u_y", "u_uv", "u_mat", "u_off", "u_alpha", "u_flip", "u_gray", "u_map"]) });
        }
        self.program.as_ref()?.as_ref().ok()
    }

    fn pair(&mut self, gl: &glow::Context) -> Option<&Program> {
        if self.pair.is_none() {
            let names = [
                "u_y0", "u_uv0", "u_y1", "u_uv1", "u_mat0", "u_mat1", "u_off0", "u_off1", "u_map0", "u_map1", "u_mode", "u_gain", "u_tint", "u_alpha", "u_flip",
                "u_gray",
            ];
            let p = unsafe { Program::new(gl, PAIR_FS, &names) };
            if let Err(_e) = &p {
                dlog!("pair shader: {_e}");
            }
            self.pair = Some(p.ok());
        }
        self.pair.as_ref()?.as_ref()
    }
}

struct Planes {
    y: glow::Texture,
    uv: glow::Texture,
    size: (usize, usize),
    /// Size of the chroma plane: half or full (stills).
    chroma: (usize, usize),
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
                self.planes = Some(Planes { y, uv, size: (0, 0), chroma: (0, 0), color: pic.color, valid: false });
            }
            let planes = self.planes.as_mut().unwrap();
            let (cw, ch) = pic.chroma_size();
            let realloc = planes.size != (pic.width, pic.height) || planes.chroma != (cw, ch);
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
            planes.chroma = (cw, ch);
            planes.color = pic.color;
            planes.valid = true;
            let err = gl.get_error();
            if err != glow::NO_ERROR {
                return Err(format!("GL error 0x{err:X} while uploading a frame"));
            }
        }
        Ok(())
    }

    /// Binds the planes to texture units `unit`, `unit + 1`; returns their colour space.
    unsafe fn bind(&self, gl: &glow::Context, unit: u32) -> Option<ColorSpace> {
        let planes = self.planes.as_ref().filter(|p| p.valid)?;
        unsafe {
            gl.active_texture(glow::TEXTURE0 + unit + 1);
            gl.bind_texture(glow::TEXTURE_2D, Some(planes.uv));
            gl.active_texture(glow::TEXTURE0 + unit);
            gl.bind_texture(glow::TEXTURE_2D, Some(planes.y));
        }
        Some(planes.color)
    }

    unsafe fn draw(&self, gl: &glow::Context, prog: &Program, alpha: f32, look: Look, map: [f32; 4]) {
        unsafe {
            let Some(color) = self.bind(gl, 0) else { return };
            let (m, off) = yuv_to_rgb(color);
            gl.use_program(Some(prog.program));
            gl.uniform_1_i32(prog.u("u_y"), 0);
            gl.uniform_1_i32(prog.u("u_uv"), 1);
            gl.uniform_matrix_3_f32_slice(prog.u("u_mat"), false, &m);
            gl.uniform_3_f32(prog.u("u_off"), off[0], off[1], off[2]);
            gl.uniform_1_f32(prog.u("u_alpha"), alpha);
            gl.uniform_4_f32(prog.u("u_map"), map[0], map[1], map[2], map[3]);
            look.set(gl, prog);
            prog.draw_quad(gl);
        }
    }
}

impl Look {
    unsafe fn set(self, gl: &glow::Context, prog: &Program) {
        let on = |b: bool| if b { 1.0 } else { 0.0 };
        unsafe {
            gl.uniform_1_f32(prog.u("u_flip"), on(self.flip));
            gl.uniform_1_f32(prog.u("u_gray"), on(self.gray));
        }
    }
}

/// Where a part of the screen, `shown`, is in a picture drawn at `rect`: tc = v_tc * xy + zw.
/// GL clamps the viewport to the window, so a zoomed-in picture is drawn as the part shown.
fn map(shown: Rect, rect: Rect) -> [f32; 4] {
    let (w, h) = (rect.width().max(1.0), rect.height().max(1.0));
    [shown.width() / w, shown.height() / h, (shown.left() - rect.left()) / w, (shown.top() - rect.top()) / h]
}

/// Paint callback drawing `surface` into `rect` with the given opacity, only inside `clip`.
pub fn paint(rect: Rect, clip: Rect, surface: Arc<Mutex<Surface>>, gpu: Arc<Mutex<Gpu>>, alpha: f32, look: Look) -> egui::PaintCallback {
    let shown = rect.intersect(clip);
    let map = map(shown, rect);
    let callback = egui_glow::CallbackFn::new(move |_info, painter| {
        let gl = painter.gl();
        let mut gpu = lock(&gpu);
        if gpu.program(gl).is_none() {
            return;
        }
        let mut s = lock(&surface);
        let uploaded = unsafe { s.upload(gl) };
        match uploaded {
            Ok(()) => unsafe { s.draw(gl, gpu.program(gl).unwrap(), alpha, look, map) },
            // Treat upload failures like a missing shader path.
            Err(e) => gpu.program = Some(Err(e)),
        }
    });
    egui::PaintCallback { rect: shown, callback: Arc::new(callback) }
}

/// How two pictures are combined by [`paint_pair`].
#[derive(Clone, Copy)]
pub enum PairMode {
    /// |first - second| times a gain.
    Difference { gain: f32 },
    /// The second as a ghost over the first.
    Ghost { tint: [f32; 3], alpha: f32 },
}

/// Paint callback combining two pictures in `rect`; `rects` are where each one is on screen
/// (they may differ in size; outside its own rect a picture is black). `rect` is best kept to
/// the part on screen. Each picture is mirrored with `look` around its own middle.
pub fn paint_pair(rect: Rect, surfaces: [Arc<Mutex<Surface>>; 2], rects: [Rect; 2], gpu: Arc<Mutex<Gpu>>, mode: PairMode, look: Look) -> egui::PaintCallback {
    let maps = [map(rect, rects[0]), map(rect, rects[1])];
    let callback = egui_glow::CallbackFn::new(move |_info, painter| {
        let gl = painter.gl();
        let mut gpu = lock(&gpu);
        if gpu.program(gl).is_none() || gpu.pair(gl).is_none() {
            return;
        }
        let prog = gpu.pair(gl).unwrap();
        let mut a = lock(&surfaces[0]);
        let mut b = lock(&surfaces[1]);
        unsafe {
            if a.upload(gl).is_err() || b.upload(gl).is_err() {
                return;
            }
            let (Some(ca), Some(cb)) = (a.bind(gl, 0), b.bind(gl, 2)) else { return };
            let (ma, oa) = yuv_to_rgb(ca);
            let (mb, ob) = yuv_to_rgb(cb);
            gl.use_program(Some(prog.program));
            for (name, unit) in [("u_y0", 0), ("u_uv0", 1), ("u_y1", 2), ("u_uv1", 3)] {
                gl.uniform_1_i32(prog.u(name), unit);
            }
            gl.uniform_matrix_3_f32_slice(prog.u("u_mat0"), false, &ma);
            gl.uniform_matrix_3_f32_slice(prog.u("u_mat1"), false, &mb);
            gl.uniform_3_f32(prog.u("u_off0"), oa[0], oa[1], oa[2]);
            gl.uniform_3_f32(prog.u("u_off1"), ob[0], ob[1], ob[2]);
            let [m0, m1] = maps;
            gl.uniform_4_f32(prog.u("u_map0"), m0[0], m0[1], m0[2], m0[3]);
            gl.uniform_4_f32(prog.u("u_map1"), m1[0], m1[1], m1[2], m1[3]);
            match mode {
                PairMode::Difference { gain } => {
                    gl.uniform_1_i32(prog.u("u_mode"), 0);
                    gl.uniform_1_f32(prog.u("u_gain"), gain);
                    gl.uniform_1_f32(prog.u("u_alpha"), 1.0);
                    gl.uniform_3_f32(prog.u("u_tint"), 1.0, 1.0, 1.0);
                }
                PairMode::Ghost { tint, alpha } => {
                    gl.uniform_1_i32(prog.u("u_mode"), 1);
                    gl.uniform_1_f32(prog.u("u_gain"), 1.0);
                    gl.uniform_1_f32(prog.u("u_alpha"), alpha);
                    gl.uniform_3_f32(prog.u("u_tint"), tint[0], tint[1], tint[2]);
                }
            }
            look.set(gl, prog);
            prog.draw_quad(gl);
        }
    });
    egui::PaintCallback { rect, callback: Arc::new(callback) }
}
