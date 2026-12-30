//! The interface without a window: feeds clicks to [`BbApp::draw`] and draws the result
//! into a PNG on the CPU. Nothing appears on the screen and nothing is cleaned.
//!
//! `BBRUST_SHOTS=<dir> cargo test shots -- --ignored` saves a picture of every screen.

use std::collections::HashMap;

use eframe::egui::{
    self, epaint, pos2, vec2, Color32, Event, FullOutput, Modifiers, PointerButton, Pos2, RawInput,
    Rect, TextureId,
};

use super::*;

const SIZE: egui::Vec2 = vec2(1040.0, 720.0);
/// The display scale of the pictures.
const SCALE: f32 = 1.25;

/// Draw one frame, feeding it `events`.
pub fn frame(app: &mut BbApp, ctx: &egui::Context, events: Vec<Event>) -> FullOutput {
    let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, SIZE));
    ctx.run(RawInput { screen_rect, events, ..Default::default() }, |ctx| app.draw(ctx))
}

pub fn click(app: &mut BbApp, ctx: &egui::Context, pos: Pos2) {
    let button = |pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    for events in [vec![Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
        frame(app, ctx, events);
    }
}

struct Texture {
    size: [usize; 2],
    pixels: Vec<Color32>,
}

/// Runs frames and keeps the textures egui hands out along the way.
struct Camera {
    ctx: egui::Context,
    textures: HashMap<TextureId, Texture>,
    last: Option<FullOutput>,
}

impl Camera {
    fn new() -> Self {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(SCALE);
        theme::apply(&ctx);
        ctx.style_mut(|style| style.interaction.tooltip_delay = 0.0);
        Camera { ctx, textures: HashMap::new(), last: None }
    }

    fn step(&mut self, app: &mut BbApp, events: Vec<Event>) {
        let ctx = self.ctx.clone();
        let mut out = frame(app, &ctx, events);
        for (id, delta) in std::mem::take(&mut out.textures_delta.set) {
            let size = delta.image.size();
            let pixels: Vec<Color32> = match &delta.image {
                epaint::ImageData::Color(image) => image.pixels.clone(),
                epaint::ImageData::Font(image) => image.srgba_pixels(None).collect(),
            };
            match delta.pos {
                None => {
                    self.textures.insert(id, Texture { size, pixels });
                }
                Some([x, y]) => {
                    let texture = self.textures.get_mut(&id).unwrap();
                    for (row, line) in pixels.chunks(size[0]).enumerate() {
                        let start = (y + row) * texture.size[0] + x;
                        texture.pixels[start..start + size[0]].copy_from_slice(line);
                    }
                }
            }
        }
        self.last = Some(out);
    }

    /// Let the layout and animations settle, then save the picture.
    fn save(&mut self, app: &mut BbApp, name: &str) {
        for _ in 0..12 {
            self.step(app, vec![]);
        }
        let out = self.last.take().unwrap();
        let (w, h) = ((SIZE.x * SCALE) as usize, (SIZE.y * SCALE) as usize);
        let mut canvas = vec![[0f32, 0.0, 0.0, 255.0]; w * h];
        for clipped in self.ctx.tessellate(out.shapes, out.pixels_per_point) {
            let epaint::Primitive::Mesh(mesh) = clipped.primitive else {
                continue;
            };
            let clip = clipped.clip_rect;
            let clip = [
                (clip.min.x * SCALE).round().max(0.0) as usize,
                (clip.min.y * SCALE).round().max(0.0) as usize,
                ((clip.max.x * SCALE).round().max(0.0) as usize).min(w),
                ((clip.max.y * SCALE).round().max(0.0) as usize).min(h),
            ];
            let texture = &self.textures[&mesh.texture_id];
            for t in mesh.indices.chunks(3) {
                let corners = [0, 1, 2].map(|i| mesh.vertices[t[i] as usize]);
                triangle(&mut canvas, w, clip, texture, corners);
            }
        }
        let bytes: Vec<u8> = canvas.iter().flatten().map(|c| c.round().clamp(0.0, 255.0) as u8).collect();
        let dir = std::env::var("BBRUST_SHOTS").map(PathBuf::from).unwrap_or(std::env::temp_dir());
        let path = dir.join(format!("{name}.png"));
        image::save_buffer(&path, &bytes, w as u32, h as u32, image::ColorType::Rgba8).unwrap();
        println!("{}", path.display());
    }
}

fn sample(texture: &Texture, uv: Pos2) -> [f32; 4] {
    let [w, h] = texture.size;
    let x = (uv.x * w as f32 - 0.5).clamp(0.0, (w - 1) as f32);
    let y = (uv.y * h as f32 - 0.5).clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x.fract(), y.fract());
    let at = |x: usize, y: usize| texture.pixels[y * w + x].to_array().map(f32::from);
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    std::array::from_fn(|i| {
        (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy
    })
}

/// Fill a triangle; colours are premultiplied and blended like egui's own renderer does.
fn triangle(
    canvas: &mut [[f32; 4]],
    width: usize,
    clip: [usize; 4],
    texture: &Texture,
    mut v: [epaint::Vertex; 3],
) {
    let edge = |a: Pos2, b: Pos2, p: Pos2| (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
    for corner in &mut v {
        corner.pos = (corner.pos.to_vec2() * SCALE).to_pos2();
    }
    let mut area = edge(v[0].pos, v[1].pos, v[2].pos);
    if area == 0.0 {
        return;
    }
    if area < 0.0 {
        v.swap(1, 2);
        area = -area;
    }
    let bound = Rect::from_points(&v.map(|c| c.pos));
    let (x0, x1) = ((bound.min.x.max(0.0) as usize).max(clip[0]), (bound.max.x.max(0.0) as usize + 1).min(clip[2]));
    let (y0, y1) = ((bound.min.y.max(0.0) as usize).max(clip[1]), (bound.max.y.max(0.0) as usize + 1).min(clip[3]));
    let sides = [(v[1].pos, v[2].pos), (v[2].pos, v[0].pos), (v[0].pos, v[1].pos)];
    for y in y0..y1 {
        for x in x0..x1 {
            let p = pos2(x as f32 + 0.5, y as f32 + 0.5);
            let weights = sides.map(|(a, b)| edge(a, b, p));
            // A pixel exactly on a shared edge belongs to one triangle only.
            let inside = weights.iter().zip(sides).all(|(w, (a, b))| {
                *w > 0.0 || (*w == 0.0 && (b.y < a.y || (b.y == a.y && b.x > a.x)))
            });
            if !inside {
                continue;
            }
            let k = weights.map(|w| w / area);
            let mix = |f: &dyn Fn(&epaint::Vertex) -> f32| f(&v[0]) * k[0] + f(&v[1]) * k[1] + f(&v[2]) * k[2];
            let texel = sample(texture, pos2(mix(&|c| c.uv.x), mix(&|c| c.uv.y)));
            let color: [f32; 4] =
                std::array::from_fn(|i| mix(&|c| f32::from(c.color.to_array()[i])) * texel[i] / 255.0);
            let under = &mut canvas[y * width + x];
            for i in 0..4 {
                under[i] = color[i] + under[i] * (1.0 - color[3] / 255.0);
            }
        }
    }
}

/// An app with invented settings and results; the user's own are not touched.
fn sample_app(lang: Lang) -> BbApp {
    let mut app = BbApp::new(None);
    app.lang = lang;
    app.selected.clear();
    app.is_admin = false;
    app.schedule = Some(Schedule::Off);
    app.exclude = vec!["D:\\Photos".into()];
    app.personal_for_good = false;
    app.status = format!("{} {}", app.backends.cleaners.len(), app.tr(Key::CleanersLoaded));
    app
}

/// Every screen in one language.
fn shoot(lang: Lang, tag: &str) {
    let mut app = sample_app(lang);
    let mut camera = Camera::new();
    app.logo = theme::logo(&camera.ctx);
    app.select(|r| r == Risk::Safe);
    camera.save(&mut app, &format!("{tag}_1_all"));

    // As on a computer without these programs.
    app.absent = ["brave", "chromium", "librewolf", "opera", "vivaldi", "zen"].map(String::from).into();
    app.rebuild_tree();
    app.open.insert("firefox".into());
    camera.save(&mut app, &format!("{tag}_2_options"));

    app.view = View::Category(Category::System);
    app.open.insert("system".into());
    // Invented, but believable: the pictures go into the README.
    let megabytes = [
        ("recycle_bin", 214), ("tmp", 862), ("shader_cache", 281), ("cryptnet_cache", 20), ("logs", 9),
        ("icon_cache", 74), ("web_cache", 31), ("crash_dumps", 12), ("windows_update", 418),
        ("thumbnails", 193), ("cache", 162), ("site_data", 96),
    ];
    for (key, _) in app.options_in(View::All).collect::<Vec<_>>() {
        if let Some((_, mb)) = megabytes.iter().find(|(id, _)| *id == key.1) {
            app.sizes.insert(key, mb * 1_013_000);
        }
    }
    let totals = Totals {
        bytes: 1_240_000_000,
        files: 8213,
        busy: 8,
        denied: 2,
        holders: vec!["Telegram Desktop".into()],
        free: Some((120_300_000_000, 121_540_000_000)),
        ..Default::default()
    };
    app.summary = Some(Summary { totals, deleted: true });
    camera.save(&mut app, &format!("{tag}_3_system"));

    // The pointer on a row whose explanation is cut short.
    camera.step(&mut app, vec![Event::PointerMoved(pos2(400.0, 683.0))]);
    camera.save(&mut app, &format!("{tag}_7_hover"));
    camera.step(&mut app, vec![Event::PointerGone]);

    app.view = View::Settings;
    camera.save(&mut app, &format!("{tag}_4_settings"));

    app.view = View::Log;
    app.show_history = true;
    let entry = |time: &str, bytes| history::Entry {
        time: time.into(),
        bytes,
        files: 512,
        errors: 1,
        what: vec!["telegram.cache".into()],
    };
    app.history = Some(vec![entry("2026-12-30 15:32", 909_200_000), entry("2026-12-23 13:00", 41_000_000)]);
    camera.save(&mut app, &format!("{tag}_5_history"));

    app.view = View::All;
    app.selected.insert(("firefox".into(), "passwords".into()));
    app.open_now = vec![("telegram".into(), "Telegram".into()), ("firefox".into(), "Firefox".into())];
    app.confirm_clean = true;
    camera.save(&mut app, &format!("{tag}_6_confirm"));
    app.confirm_clean = false;
}

#[test]
#[ignore = "saves pictures; run on request"]
fn shots_ru() {
    shoot(Lang::Ru, "ru");
}

#[test]
#[ignore = "saves pictures; run on request"]
fn shots_en() {
    shoot(Lang::En, "en");
}
