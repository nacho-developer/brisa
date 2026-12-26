//! Rasterizado de glifos con CoreText y atlas de texturas compartido.

use std::collections::HashMap;
use std::ffi::c_void;
use std::hash::{BuildHasherDefault, Hasher};
use std::ptr::{NonNull, null};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSFont, NSFontWeightBold, NSFontWeightMedium, NSFontWeightRegular, NSGraphicsContext, NSImage,
    NSImageSymbolConfiguration,
};
use objc2_foundation::{NSPoint, NSRect, NSString};
use objc2_core_foundation::{
    CFAttributedString, CFDictionary, CFRange, CFRetained, CFString, CFType, kCFBooleanTrue,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGImageByteOrderInfo,
};
use objc2_core_text::{
    CTFont, CTFontSymbolicTraits, CTFontUIFontType, CTLine, CTLineBoundsOptions,
    kCTFontAttributeName, kCTForegroundColorFromContextAttributeName,
};
use objc2_metal::{
    MTLDevice, MTLOrigin, MTLPixelFormat, MTLRegion, MTLSize, MTLStorageMode, MTLTexture,
    MTLTextureDescriptor, MTLTextureUsage,
};

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UI: u8 = 4;

type Device = ProtocolObject<dyn MTLDevice>;
type Texture = Retained<ProtocolObject<dyn MTLTexture>>;

/// Hasher mínimo para claves pequeñas: SipHash es innecesario por cada celda.
#[derive(Default)]
pub struct Fx(u64);
impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(*b as u64);
        }
    }
    fn write_u8(&mut self, v: u8) {
        self.write_u64(v as u64);
    }
    fn write_u16(&mut self, v: u16) {
        self.write_u64(v as u64);
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}
type Map<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

#[derive(Clone, Copy, Default, Debug)]
pub struct Glyph {
    pub uv: [u16; 4],
    /// Desplazamiento desde el origen (x) y la línea base (y, hacia abajo).
    pub off: [i16; 2],
    pub advance: f32,
    pub color: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Metrics {
    pub cw: f32,
    pub ch: f32,
    pub baseline: f32,
    pub line: f32,
}

struct Atlas {
    tex: Option<Texture>,
    size: u16,
    format: MTLPixelFormat,
    bpp: usize,
    x: u16,
    y: u16,
    shelf: u16,
}

impl Atlas {
    fn new(size: u16, format: MTLPixelFormat, bpp: usize) -> Self {
        Self { tex: None, size, format, bpp, x: 0, y: 0, shelf: 0 }
    }

    fn clear(&mut self) {
        // Textura nueva: un frame en vuelo puede seguir leyendo la anterior.
        self.tex = None;
        (self.x, self.y, self.shelf) = (0, 0, 0);
    }

    fn texture(&mut self, device: &Device) -> &Texture {
        self.tex.get_or_insert_with(|| unsafe {
            let d = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                self.format,
                self.size as usize,
                self.size as usize,
                false,
            );
            d.setUsage(MTLTextureUsage::ShaderRead);
            d.setStorageMode(MTLStorageMode::Shared);
            device.newTextureWithDescriptor(&d).expect("no se pudo crear el atlas")
        })
    }

    /// `None` si no cabe.
    fn insert(&mut self, device: &Device, w: u16, h: u16, data: &[u8]) -> Option<[u16; 4]> {
        if self.x + w + 1 > self.size {
            self.x = 0;
            self.y += self.shelf;
            self.shelf = 0;
        }
        if w + 1 > self.size || self.y + h + 1 > self.size {
            return None;
        }
        let (x, y) = (self.x, self.y);
        let bpr = w as usize * self.bpp;
        debug_assert!(data.len() >= bpr * h as usize);
        let region = MTLRegion {
            origin: MTLOrigin { x: x as usize, y: y as usize, z: 0 },
            size: MTLSize { width: w as usize, height: h as usize, depth: 1 },
        };
        let ptr = NonNull::new(data.as_ptr() as *mut c_void)?;
        unsafe {
            self.texture(device)
                .replaceRegion_mipmapLevel_withBytes_bytesPerRow(region, 0, ptr, bpr);
        }
        self.x += w + 1;
        self.shelf = self.shelf.max(h + 1);
        Some([x, y, w, h])
    }
}

struct Faces {
    fonts: [CFRetained<CTFont>; 6],
    metrics: Metrics,
}

pub struct Fonts {
    device: Retained<Device>,
    family: Option<String>,
    faces: Map<u16, Faces>,
    chars: Map<(char, u8, u16), Glyph>,
    clusters: Map<(String, u8, u16), Glyph>,
    icons: Map<(&'static str, u16), Glyph>,
    mask: Atlas,
    color: Atlas,
    /// Se incrementa al vaciar el atlas: los UV ya emitidos dejan de valer.
    pub generation: u32,
}

impl Fonts {
    pub fn new(device: Retained<Device>, family: Option<String>) -> Self {
        Self {
            device,
            family,
            faces: Map::default(),
            chars: Map::default(),
            clusters: Map::default(),
            icons: Map::default(),
            mask: Atlas::new(1024, MTLPixelFormat::R8Unorm, 1),
            color: Atlas::new(512, MTLPixelFormat::BGRA8Unorm, 4),
            generation: 0,
        }
    }

    pub fn textures(&mut self) -> (Texture, Option<Texture>) {
        (self.mask.texture(&self.device).clone(), self.color.tex.clone())
    }

    fn faces(&mut self, px: u16) -> &Faces {
        let family = &self.family;
        self.faces.entry(px).or_insert_with(|| load_faces(family.as_deref(), px))
    }

    pub fn metrics(&mut self, px: u16) -> Metrics {
        self.faces(px).metrics
    }

    pub fn char(&mut self, c: char, style: u8, px: u16) -> Glyph {
        if let Some(g) = self.chars.get(&(c, style, px)) {
            return *g;
        }
        let m = self.metrics(px);
        let builtin = if style & UI == 0 { crate::boxdraw::draw(c, m.cw as usize, m.ch as usize) } else { None };
        let g = match builtin {
            Some(bits) => {
                let uv = self.store(false, m.cw as u16, m.ch as u16, &bits);
                Glyph { uv, off: [0, -(m.baseline as i16)], advance: m.cw, color: false }
            },
            None => self.raster(c.encode_utf8(&mut [0; 4]), style, px),
        };
        self.chars.insert((c, style, px), g);
        g
    }

    /// Carácter base + combinantes (acentos NFD, emoji ZWJ, banderas...).
    pub fn cluster(&mut self, s: String, style: u8, px: u16) -> Glyph {
        let key = (s, style, px);
        if let Some(g) = self.clusters.get(&key) {
            return *g;
        }
        let g = self.raster(&key.0, style, px);
        self.clusters.insert(key, g);
        g
    }

    /// Símbolo del sistema (SF Symbols) como máscara, para teñirlo al dibujar.
    pub fn icon(&mut self, name: &'static str, px: u16) -> Glyph {
        if let Some(g) = self.icons.get(&(name, px)) {
            return *g;
        }
        let g = self.raster_icon(name, px).unwrap_or_default();
        self.icons.insert((name, px), g);
        g
    }

    fn raster_icon(&mut self, name: &str, px: u16) -> Option<Glyph> {
        let img = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
        let conf = NSImageSymbolConfiguration::configurationWithPointSize_weight(px as f64, unsafe { NSFontWeightMedium });
        let img = img.imageWithSymbolConfiguration(&conf)?;
        let size = img.size();
        let (w, h) = (size.width.ceil() as usize, size.height.ceil() as usize);
        if w == 0 || h == 0 || w > 500 || h > 500 {
            return None;
        }
        let mut buf = vec![0u8; w * h * 4];
        let space = CGColorSpace::new_device_rgb();
        let ptr = buf.as_mut_ptr() as *mut c_void;
        let info = CGImageAlphaInfo::PremultipliedLast.0;
        let ctx = unsafe { CGBitmapContextCreate(ptr, w, h, 8, w * 4, space.as_deref(), info) }?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&NSGraphicsContext::graphicsContextWithCGContext_flipped(&ctx, false)));
        img.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), size));
        NSGraphicsContext::restoreGraphicsState_class();
        drop(ctx);
        let mask: Vec<u8> = buf.as_chunks::<4>().0.iter().map(|p| p[3]).collect();
        let uv = self.store(false, w as u16, h as u16, &mask);
        Some(Glyph { uv, off: [0, 0], advance: w as f32, color: false })
    }

    fn store(&mut self, color: bool, w: u16, h: u16, data: &[u8]) -> [u16; 4] {
        let device = self.device.clone();
        let atlas = if color { &mut self.color } else { &mut self.mask };
        if let Some(uv) = atlas.insert(&device, w, h, data) {
            return uv;
        }
        self.chars.clear();
        self.clusters.clear();
        self.icons.clear();
        self.mask.clear();
        self.color.clear();
        self.generation += 1;
        let atlas = if color { &mut self.color } else { &mut self.mask };
        atlas.insert(&device, w, h, data).unwrap_or_default()
    }

    fn raster(&mut self, s: &str, style: u8, px: u16) -> Glyph {
        let idx = if style & UI != 0 { 4 + (style & BOLD) } else { style & 3 } as usize;
        let font = self.faces(px).fonts[idx].clone();
        unsafe {
            let text = CFString::from_str(s);
            let len = s.encode_utf16().count() as isize;
            let fallback = font.for_string(&text, CFRange { location: 0, length: len });
            let color = fallback.symbolic_traits().contains(CTFontSymbolicTraits::TraitColorGlyphs);

            let yes = kCFBooleanTrue.expect("kCFBooleanTrue");
            let keys: [&CFString; 2] = [kCTFontAttributeName, kCTForegroundColorFromContextAttributeName];
            let vals: [&CFType; 2] = [font.as_ref(), yes.as_ref()];
            let attrs = CFDictionary::from_slices(&keys, &vals);
            let Some(string) = CFAttributedString::new(None, Some(&text), Some(attrs.as_opaque())) else {
                return Glyph::default();
            };
            let line = CTLine::with_attributed_string(&string);
            let (mut asc, mut desc) = (0.0, 0.0);
            let advance = line.typographic_bounds(&mut asc, &mut desc, std::ptr::null_mut());
            let empty = Glyph { advance: advance as f32, ..Default::default() };

            // Caja en coordenadas CG (y hacia arriba) con 1px de margen para el AA.
            let (x0, y0, x1, y1) = if color {
                (0.0, -desc, advance, asc)
            } else {
                let b = line.bounds_with_options(CTLineBoundsOptions::UseGlyphPathBounds);
                if !(b.size.width > 0.0 && b.size.height > 0.0) || !b.origin.x.is_finite() {
                    return empty;
                }
                (b.origin.x, b.origin.y, b.origin.x + b.size.width, b.origin.y + b.size.height)
            };
            let (x0, y0) = (x0.floor() - 1.0, y0.floor() - 1.0);
            let (w, h) = ((x1.ceil() + 1.0 - x0) as usize, (y1.ceil() + 1.0 - y0) as usize);
            if w > 500 || h > 500 {
                return empty;
            }
            let bpp = if color { 4 } else { 1 };
            let mut buf = vec![0u8; w * h * bpp];
            let (space, info) = if color {
                let info = CGImageAlphaInfo::PremultipliedFirst.0 | CGImageByteOrderInfo::Order32Little.0;
                (CGColorSpace::new_device_rgb(), info)
            } else {
                (CGColorSpace::new_device_gray(), CGImageAlphaInfo::None.0)
            };
            let ptr = buf.as_mut_ptr() as *mut c_void;
            let Some(ctx) = CGBitmapContextCreate(ptr, w, h, 8, w * bpp, space.as_deref(), info) else {
                return empty;
            };
            let c = Some(&*ctx);
            CGContext::set_should_antialias(c, true);
            CGContext::set_allows_font_smoothing(c, false);
            CGContext::set_should_smooth_fonts(c, false);
            CGContext::set_gray_fill_color(c, 1.0, 1.0);
            CGContext::set_text_position(c, -x0, -y0);
            line.draw(&ctx);
            drop(ctx);

            let uv = self.store(color, w as u16, h as u16, &buf);
            Glyph { uv, off: [x0 as i16, -(y0 as i16 + h as i16)], advance: advance as f32, color }
        }
    }
}

fn load_faces(family: Option<&str>, px: u16) -> Faces {
    let size = px as f64;
    unsafe {
        let system = |weight| {
            let ns = NSFont::monospacedSystemFontOfSize_weight(size, weight);
            // NSFont y CTFont son "toll-free bridged".
            let ptr = NonNull::new(Retained::as_ptr(&ns) as *mut CTFont).expect("NSFont nulo");
            CFRetained::retain(ptr)
        };
        let with = |f: &CTFont, t: CTFontSymbolicTraits| f.copy_with_symbolic_traits(size, null(), t, t);
        let (regular, bold) = match family.unwrap_or("Menlo") {
            "system" => (system(NSFontWeightRegular), system(NSFontWeightBold)),
            name => {
                let r = CTFont::with_name(&CFString::from_str(name), size, null());
                let b = with(&r, CTFontSymbolicTraits::TraitBold).unwrap_or_else(|| r.clone());
                (r, b)
            },
        };
        let italic = with(&regular, CTFontSymbolicTraits::TraitItalic).unwrap_or_else(|| regular.clone());
        let bold_italic = with(&bold, CTFontSymbolicTraits::TraitItalic).unwrap_or_else(|| bold.clone());
        let ui = |t| CTFont::new_ui_font_for_language(t, size, None).unwrap_or_else(|| regular.clone());

        let mut ch = b'M' as u16;
        let mut glyph = 0u16;
        regular.glyphs_for_characters(NonNull::from(&mut ch), NonNull::from(&mut glyph), 1);
        let advance = regular.advances_for_glyphs(
            objc2_core_text::CTFontOrientation::Horizontal,
            NonNull::from(&mut glyph),
            std::ptr::null_mut(),
            1,
        );
        let (asc, desc) = (regular.ascent(), regular.descent());
        let ch = ((asc + desc) * 1.06).round();
        let metrics = Metrics {
            cw: advance.round().max(1.0) as f32,
            ch: ch.max(1.0) as f32,
            baseline: ((ch - asc - desc) / 2.0 + asc).round() as f32,
            line: (size / 14.0).round().max(1.0) as f32,
        };
        Faces {
            fonts: [
                regular.clone(),
                bold,
                italic,
                bold_italic,
                ui(CTFontUIFontType::System),
                ui(CTFontUIFontType::EmphasizedSystem),
            ],
            metrics,
        }
    }
}

