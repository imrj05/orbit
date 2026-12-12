//! Capture the previous color pass, blur its clipped neighborhood, and replace
//! just the rounded marker area before the scene draws the marker's tint.
use super::*;
use gpui::{Quad, backdrop_blur_fades, backdrop_blur_sample_bounds};
use objc2::{
    msg_send,
    rc::Allocated,
    runtime::{AnyClass, AnyObject},
};
use objc2_metal::{MTLBlitCommandEncoder, MTLOrigin, MTLSize};
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[link(name = "MetalPerformanceShaders", kind = "framework")]
unsafe extern "C" {}

type Texture = Retained<ProtocolObject<dyn MTLTexture>>;

#[derive(Default)]
pub(super) struct Cache {
    kernels: Vec<(f32, Retained<AnyObject>)>,
    scratch: Vec<(Texture, Texture)>,
    last_used: Option<Instant>,
}

impl Cache {
    pub(super) fn begin_frame(&mut self, active: bool) {
        if !active
            && self
                .last_used
                .is_some_and(|t| t.elapsed() > Duration::from_secs(2))
        {
            *self = Self::default();
        }
    }

    fn kernel(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        sigma: f32,
    ) -> Option<Retained<AnyObject>> {
        if let Some(i) = self
            .kernels
            .iter()
            .position(|(s, _)| (s - sigma).abs() < 0.01)
        {
            let entry = self.kernels.remove(i);
            self.kernels.push(entry.clone());
            return Some(entry.1);
        }
        let class = AnyClass::get(c"MPSImageGaussianBlur")?;
        // SAFETY: MPSImageGaussianBlur takes a live MTLDevice and a positive
        // float sigma. objc2 transfers the initialized object's +1 into Retained.
        let kernel = unsafe {
            let allocated: Allocated<AnyObject> = msg_send![class, alloc];
            let initialized: Option<Retained<AnyObject>> =
                msg_send![allocated, initWithDevice: device, sigma: sigma];
            let kernel = initialized?;
            // MPSImageEdgeModeClamp avoids transparent black at window edges.
            let _: () = msg_send![&*kernel, setEdgeMode: 1usize];
            kernel
        };
        if self.kernels.len() >= 4 {
            self.kernels.remove(0);
        }
        self.kernels.push((sigma, kernel.clone()));
        Some(kernel)
    }

    fn textures(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        format: MTLPixelFormat,
        size: MTLSize,
    ) -> Result<(Texture, Texture)> {
        // MPS processes the whole texture, so reuse only exact matches.
        if let Some(i) = self.scratch.iter().position(|(t, _)| {
            t.pixelFormat() == format && t.width() == size.width && t.height() == size.height
        }) {
            let pair = self.scratch.remove(i);
            self.scratch.push(pair.clone());
            return Ok(pair);
        }
        let descriptor = MTLTextureDescriptor::new();
        // SAFETY: capture clips the nonempty 2D region to the target texture.
        unsafe {
            descriptor.setWidth(size.width);
            descriptor.setHeight(size.height);
        }
        descriptor.setPixelFormat(format);
        descriptor.setStorageMode(MTLStorageMode::Private);
        descriptor.setUsage(MTLTextureUsage::ShaderRead | MTLTextureUsage::ShaderWrite);
        let allocate = || {
            device
                .newTextureWithDescriptor(&descriptor)
                .context("allocating backdrop texture")
        };
        let pair = (allocate()?, allocate()?);
        // Retain up to four BGRA8 pairs, totaling at most 64 MiB.
        const MAX_PIXELS: usize = 64 * 1024 * 1024 / 8;
        let pixels = size.width * size.height;
        if pixels <= MAX_PIXELS {
            while self.scratch.len() >= 4
                || self
                    .scratch
                    .iter()
                    .map(|(t, _)| t.width() * t.height())
                    .sum::<usize>()
                    > MAX_PIXELS - pixels
            {
                self.scratch.remove(0);
            }
            self.scratch.push(pair.clone());
        }
        Ok(pair)
    }

    pub(super) fn capture(
        &mut self,
        device: &ProtocolObject<dyn MTLDevice>,
        buffer: &ProtocolObject<dyn MTLCommandBuffer>,
        target: &ProtocolObject<dyn MTLTexture>,
        quad: &Quad,
        sigma: f32,
    ) -> Result<Option<Composite>> {
        let clipped = quad.bounds.intersect(&quad.content_mask.bounds);
        if !cfg!(target_os = "macos")
            || sigma <= 0.
            || clipped.size.width.0 <= 0.
            || clipped.size.height.0 <= 0.
        {
            return Ok(None);
        }
        let sample = backdrop_blur_sample_bounds(clipped, sigma);
        let x = sample.origin.x.0.max(0.) as usize;
        let y = sample.origin.y.0.max(0.) as usize;
        let right = ((sample.origin.x.0 + sample.size.width.0) as usize).min(target.width());
        let bottom = ((sample.origin.y.0 + sample.size.height.0) as usize).min(target.height());
        if right <= x || bottom <= y {
            return Ok(None);
        }
        let Some(kernel) = self.kernel(device, sigma) else {
            return Ok(None);
        };
        let size = MTLSize {
            width: right - x,
            height: bottom - y,
            depth: 1,
        };
        let (original, blurred) = self.textures(device, target.pixelFormat(), size)?;
        self.last_used = Some(Instant::now());
        let blit = buffer
            .blitCommandEncoder()
            .context("creating backdrop blit encoder")?;
        // SAFETY: both textures have the same format and the source rectangle
        // is inside the target and exactly fills the destination at level zero.
        unsafe {
            blit.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toTexture_destinationSlice_destinationLevel_destinationOrigin(
                target, 0, 0, MTLOrigin { x, y, z: 0 }, size, &original, 0, 0, MTLOrigin { x: 0, y: 0, z: 0 });
        }
        blit.endEncoding();
        // SAFETY: MPSUnaryImageKernel encodes into the same live command buffer
        // with distinct, equally sized shader-readable/writable textures.
        unsafe {
            let _: () = msg_send![&*kernel, encodeToCommandBuffer: buffer, sourceTexture: &*original, destinationTexture: &*blurred];
        }
        let params = Params {
            origin: [quad.bounds.origin.x.0, quad.bounds.origin.y.0],
            size: [quad.bounds.size.width.0, quad.bounds.size.height.0],
            clip_origin: [clipped.origin.x.0, clipped.origin.y.0],
            clip_size: [clipped.size.width.0, clipped.size.height.0],
            region_origin: [x as f32, y as f32],
            region_size: [size.width as f32, size.height as f32],
            viewport_size: [target.width() as f32, target.height() as f32],
            corner_radii: [
                quad.corner_radii.top_left.0,
                quad.corner_radii.top_right.0,
                quad.corner_radii.bottom_left.0,
                quad.corner_radii.bottom_right.0,
            ],
            fade: u32::from(backdrop_blur_fades(quad)),
            padding: 0,
        };
        Ok(Some(Composite {
            params,
            original,
            blurred,
        }))
    }
}

// Matches BackdropCompositeParams in shaders.metal.
#[repr(C, align(8))]
struct Params {
    origin: [f32; 2],
    size: [f32; 2],
    clip_origin: [f32; 2],
    clip_size: [f32; 2],
    region_origin: [f32; 2],
    region_size: [f32; 2],
    viewport_size: [f32; 2],
    corner_radii: [f32; 4],
    fade: u32,
    padding: u32,
}
const _: () = assert!(mem::size_of::<Params>() == 80 && mem::offset_of!(Params, fade) == 72);

pub(super) struct Composite {
    params: Params,
    original: Texture,
    blurred: Texture,
}

impl Composite {
    pub(super) fn draw(
        self,
        encoder: &ProtocolObject<dyn MTLRenderCommandEncoder>,
        pipeline: &ProtocolObject<dyn MTLRenderPipelineState>,
    ) {
        encoder.setRenderPipelineState(pipeline);
        let bytes = ptr::NonNull::from(&self.params).cast();
        let length = mem::size_of::<Params>();
        // SAFETY: Metal copies the uniforms and retains the textures. Both
        // shader stages use slot zero; the vertex shader emits two triangles.
        unsafe {
            encoder.setVertexBytes_length_atIndex(bytes, length, 0);
            encoder.setFragmentBytes_length_atIndex(bytes, length, 0);
            encoder.setFragmentTexture_atIndex(Some(&self.blurred), 0);
            encoder.setFragmentTexture_atIndex(Some(&self.original), 1);
            encoder.drawPrimitives_vertexStart_vertexCount(MTLPrimitiveType::Triangle, 0, 6);
        }
    }
}
