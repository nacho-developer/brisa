//! Renderer Metal: todo se dibuja con un único tipo de quad instanciado.

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::CGSize;
use objc2_foundation::NSString;
use objc2_metal::*;
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

use crate::font::{Fonts, Glyph, UI};
use crate::theme::Rgba;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }
    pub fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Inst {
    rect: [f32; 4],
    uv: [u16; 4],
    color: Rgba,
    params: u32,
}

/// Lista de quads. `clips` marca desde qué índice se aplica cada recorte.
#[derive(Default)]
pub struct Quads(pub Vec<Inst>, pub Vec<(usize, Rect)>);

impl Quads {
    pub fn clear(&mut self) {
        self.0.clear();
        self.1.clear();
    }
    /// Recorta lo que se dibuje a partir de aquí.
    pub fn clip(&mut self, r: Rect) {
        self.1.push((self.0.len(), r));
    }
    pub fn icon(&mut self, f: &mut Fonts, name: &'static str, px: u16, center: (f32, f32), color: Rgba) {
        let g = f.icon(name, px);
        let (x, y) = (center.0 - g.uv[2] as f32 / 2.0, center.1 - g.uv[3] as f32 / 2.0);
        self.glyph(g, x.round(), y.round(), color);
    }
    /// Texto monoespaciado; devuelve el ancho.
    pub fn mono(&mut self, f: &mut Fonts, s: &str, pos: (f32, f32), px: u16, style: u8, color: Rgba) -> f32 {
        let cw = f.metrics(px).cw;
        let mut n = 0.0;
        for c in s.chars() {
            let g = f.char(c, style, px);
            self.glyph(g, pos.0 + n * cw, pos.1, color);
            n += 1.0;
        }
        n * cw
    }
    pub fn rect(&mut self, r: Rect, color: Rgba) {
        self.shape(r, color, 0.0, 0.0);
    }
    pub fn shape(&mut self, r: Rect, color: Rgba, radius: f32, border: f32) {
        let params = (radius as u32).min(255) << 8 | (border as u32).min(255) << 16;
        self.0.push(Inst { rect: [r.x, r.y, r.w, r.h], uv: [0; 4], color, params });
    }
    pub fn glyph(&mut self, g: Glyph, x: f32, baseline: f32, color: Rgba) {
        if g.uv[2] == 0 {
            return;
        }
        let rect = [x + g.off[0] as f32, baseline + g.off[1] as f32, g.uv[2] as f32, g.uv[3] as f32];
        self.0.push(Inst { rect, uv: g.uv, color, params: 1 + g.color as u32 });
    }
    /// Texto de interfaz de una línea, recortado con «…». Devuelve el ancho.
    #[allow(clippy::too_many_arguments)]
    pub fn label(&mut self, f: &mut Fonts, s: &str, pos: (f32, f32), px: u16, style: u8, max: f32, color: Rgba) -> f32 {
        let dots = f.char('…', style | UI, px);
        let total: f32 = s.chars().map(|c| f.char(c, style | UI, px).advance).sum();
        let mut x = 0.0;
        for c in s.chars() {
            let g = f.char(c, style | UI, px);
            if total > max && x + g.advance + dots.advance > max {
                self.glyph(dots, (pos.0 + x).round(), pos.1, color);
                return x + dots.advance;
            }
            self.glyph(g, (pos.0 + x).round(), pos.1, color);
            x += g.advance;
        }
        x
    }
}

pub fn label_width(f: &mut Fonts, s: &str, px: u16, style: u8) -> f32 {
    s.chars().map(|c| f.char(c, style | UI, px).advance).sum()
}

type Buffer = Retained<ProtocolObject<dyn MTLBuffer>>;

pub struct Gpu {
    pub device: Retained<ProtocolObject<dyn MTLDevice>>,
    queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
    pipeline: Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
}

/// Capa y buffers de una ventana.
pub struct Surface {
    pub layer: Retained<CAMetalLayer>,
    buffers: [Option<Buffer>; 3],
    next: usize,
}

impl Gpu {
    pub fn new() -> Self {
        let device = MTLCreateSystemDefaultDevice().expect("Este Mac no soporta Metal");
        let queue = device.newCommandQueue().expect("cola Metal");
        let src = NSString::from_str(include_str!("shader.metal"));
        let lib = device.newLibraryWithSource_options_error(&src, None).expect("shader");
        let desc = MTLRenderPipelineDescriptor::new();
        desc.setVertexFunction(lib.newFunctionWithName(&NSString::from_str("vs")).as_deref());
        desc.setFragmentFunction(lib.newFunctionWithName(&NSString::from_str("fs")).as_deref());
        let att = unsafe { desc.colorAttachments().objectAtIndexedSubscript(0) };
        att.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        att.setBlendingEnabled(true);
        att.setSourceRGBBlendFactor(MTLBlendFactor::One);
        att.setSourceAlphaBlendFactor(MTLBlendFactor::One);
        att.setDestinationRGBBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        att.setDestinationAlphaBlendFactor(MTLBlendFactor::OneMinusSourceAlpha);
        let pipeline = device.newRenderPipelineStateWithDescriptor_error(&desc).expect("pipeline");
        Self { device, queue, pipeline }
    }

    pub fn surface(&self) -> Surface {
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&self.device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setMaximumDrawableCount(2);
        layer.setOpaque(true);
        Surface { layer, buffers: [None, None, None], next: 0 }
    }

    /// Codifica los quads sobre `target`.
    fn encode(
        &self,
        s: &mut Surface,
        target: &ProtocolObject<dyn MTLTexture>,
        size: (u32, u32),
        fonts: &mut Fonts,
        bg: Rgba,
        quads: &Quads,
    ) -> Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        let bytes = std::mem::size_of_val(&quads.0[..]).max(1);
        // Como mucho hay 2 drawables en vuelo, así que 3 buffers nunca se pisan.
        s.next = (s.next + 1) % 3;
        let slot = &mut s.buffers[s.next];
        if slot.as_ref().is_none_or(|b| b.length() < bytes) {
            let cap = bytes.next_power_of_two().max(64 * 1024);
            *slot = self.device.newBufferWithLength_options(cap, MTLResourceOptions::StorageModeShared);
        }
        let buf = slot.as_ref()?;
        unsafe {
            std::ptr::copy_nonoverlapping(quads.0.as_ptr() as *const u8, buf.contents().as_ptr() as *mut u8, std::mem::size_of_val(&quads.0[..]));
        }
        let pass = MTLRenderPassDescriptor::new();
        let att = unsafe { pass.colorAttachments().objectAtIndexedSubscript(0) };
        att.setTexture(Some(target));
        att.setLoadAction(MTLLoadAction::Clear);
        att.setStoreAction(MTLStoreAction::Store);
        let c = |v: u8| v as f64 / 255.0;
        att.setClearColor(MTLClearColor { red: c(bg[0]), green: c(bg[1]), blue: c(bg[2]), alpha: 1.0 });
        let cmd = self.queue.commandBuffer()?;
        let enc = cmd.renderCommandEncoderWithDescriptor(&pass)?;
        let (mask, color) = fonts.textures();
        let view = [size.0 as f32, size.1 as f32];
        enc.setRenderPipelineState(&self.pipeline);
        unsafe {
            enc.setVertexBuffer_offset_atIndex(Some(buf), 0, 0);
            enc.setVertexBytes_length_atIndex(NonNull::from(&view).cast::<c_void>(), 8, 1);
            enc.setFragmentTexture_atIndex(Some(&mask), 0);
            enc.setFragmentTexture_atIndex(Some(color.as_ref().unwrap_or(&mask)), 1);
        }
        let full = (0, Rect::new(0.0, 0.0, view[0], view[1]));
        let ends = quads.1.iter().map(|c| c.0).chain([quads.0.len()]);
        for ((start, r), end) in std::iter::once(&full).chain(&quads.1).zip(ends) {
            // El recorte debe caer dentro de la textura, o Metal aborta.
            let (x0, y0) = (r.x.clamp(0.0, view[0]) as usize, r.y.clamp(0.0, view[1]) as usize);
            let (x1, y1) = ((r.x + r.w).clamp(0.0, view[0]) as usize, (r.y + r.h).clamp(0.0, view[1]) as usize);
            if end <= *start || x1 <= x0 || y1 <= y0 {
                continue;
            }
            enc.setScissorRect(MTLScissorRect { x: x0, y: y0, width: x1 - x0, height: y1 - y0 });
            unsafe {
                enc.setVertexBuffer_offset_atIndex(Some(buf), start * size_of::<Inst>(), 0);
                enc.drawPrimitives_vertexStart_vertexCount_instanceCount(MTLPrimitiveType::TriangleStrip, 0, 4, end - start);
            }
        }
        enc.endEncoding();
        Some(cmd)
    }

    /// Dibuja en una textura y devuelve los píxeles BGRA (solo pruebas).
    #[cfg(feature = "selftest")]
    pub fn capture(&self, s: &mut Surface, size: (u32, u32), fonts: &mut Fonts, bg: Rgba, quads: &Quads) -> Vec<u8> {
        let (w, h) = (size.0 as usize, size.1 as usize);
        let mut out = vec![0u8; w * h * 4];
        unsafe {
            let d = MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm, w, h, false,
            );
            d.setUsage(MTLTextureUsage::RenderTarget);
            d.setStorageMode(MTLStorageMode::Shared);
            let t = self.device.newTextureWithDescriptor(&d).unwrap();
            let cmd = self.encode(s, &t, size, fonts, bg, quads).unwrap();
            cmd.commit();
            cmd.waitUntilCompleted();
            let region = MTLRegion {
                origin: MTLOrigin { x: 0, y: 0, z: 0 },
                size: MTLSize { width: w, height: h, depth: 1 },
            };
            let ptr = NonNull::new(out.as_mut_ptr().cast()).unwrap();
            t.getBytes_bytesPerRow_fromRegion_mipmapLevel(ptr, w * 4, region, 0);
        }
        out
    }

    pub fn present(&self, s: &mut Surface, size: (u32, u32), fonts: &mut Fonts, bg: Rgba, quads: &Quads) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        autoreleasepool(|_| {
            let want = CGSize { width: size.0 as f64, height: size.1 as f64 };
            if s.layer.drawableSize() != want {
                s.layer.setDrawableSize(want);
            }
            let Some(drawable) = s.layer.nextDrawable() else { return };
            let target = drawable.texture();
            if let Some(cmd) = self.encode(s, &target, size, fonts, bg, quads) {
                cmd.presentDrawable(ProtocolObject::from_ref(&*drawable));
                cmd.commit();
            }
        });
    }
}
