// todo("windows"): remove
#![cfg_attr(windows, allow(dead_code))]

use crate::{Bounds, ContentMask, ScaledPixels, bounds_tree::BoundsTree};
mod backdrop;
mod batches;
mod primitives;
mod rounded_clip;
pub use rounded_clip::{RoundedClip, RoundedClipBoundary};

pub use backdrop::BackdropBlur;
use batches::BatchIterator;
pub use batches::PrimitiveBatch;
pub use primitives::*;

use std::{fmt::Debug, ops::Range};

#[allow(non_camel_case_types, unused)]
#[expect(missing_docs)]
pub type PathVertex_ScaledPixels = PathVertex<ScaledPixels>;

#[expect(missing_docs)]
pub type DrawOrder = u32;

/// A boolean stored as a `u32` so that GPU-facing structs contain no
/// compiler-inserted padding bytes, which would be undefined behavior to
/// reinterpret as `&[u8]` when writing instance buffers. Guaranteed to be
/// `0` or `1` by construction; shaders read it as a `u32`/`uint`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct PaddedBool32(u32);

impl From<bool> for PaddedBool32 {
    fn from(value: bool) -> Self {
        PaddedBool32(value as u32)
    }
}

#[derive(Default)]
#[expect(missing_docs)]
pub struct Scene {
    pub(crate) paint_operations: Vec<PaintOperation>,
    pub(crate) primitive_bounds: BoundsTree<ScaledPixels>,
    layer_stack: Vec<DrawOrder>,
    minimum_order: DrawOrder,
    maximum_order: DrawOrder,
    pub rounded_clips: Vec<RoundedClipBoundary>,
    pub backdrop_blurs: Vec<BackdropBlur>,
    pub shadows: Vec<Shadow>,
    pub quads: Vec<Quad>,
    pub paths: Vec<Path<ScaledPixels>>,
    pub underlines: Vec<Underline>,
    pub monochrome_sprites: Vec<MonochromeSprite>,
    pub subpixel_sprites: Vec<SubpixelSprite>,
    pub polychrome_sprites: Vec<PolychromeSprite>,
    pub surfaces: Vec<PaintSurface>,
    pub(crate) sort_scratch: crate::fast::scene::SortScratch,
    pub(crate) fast_rounded_clip: crate::fast::rounded_clip::SceneClips,
    pub layers: crate::fast::layers::scene::SceneLayers,
    pub(crate) paint_scale: Option<(crate::Point<ScaledPixels>, f32)>,
}

#[expect(missing_docs)]
impl Scene {
    pub fn clear(&mut self) {
        crate::fast::rounded_clip::clear(self);
        self.paint_operations.clear();
        self.primitive_bounds.clear();
        self.layer_stack.clear();
        self.minimum_order = 0;
        self.maximum_order = 0;
        self.rounded_clips.clear();
        self.backdrop_blurs.clear();
        self.paths.clear();
        self.shadows.clear();
        self.quads.clear();
        self.underlines.clear();
        self.monochrome_sprites.clear();
        self.subpixel_sprites.clear();
        self.polychrome_sprites.clear();
        self.surfaces.clear();
        crate::fast::layers::scene::SceneLayers::clear(&mut self.layers);
        self.paint_scale = None;
    }

    pub fn len(&self) -> usize {
        self.paint_operations.len()
    }

    pub fn push_layer(&mut self, bounds: Bounds<ScaledPixels>) {
        let order = if self.minimum_order == 0 {
            self.primitive_bounds.insert(bounds)
        } else {
            self.primitive_bounds
                .insert_with_min_order(bounds, self.minimum_order)
        };
        self.maximum_order = self.maximum_order.max(order);
        self.layer_stack.push(order);
        self.paint_operations
            .push(PaintOperation::StartLayer(bounds));
    }

    pub fn pop_layer(&mut self) {
        self.layer_stack.pop();
        self.paint_operations.push(PaintOperation::EndLayer);
    }

    pub fn insert_primitive(&mut self, primitive: impl Into<Primitive>) {
        self.insert_primitive_with_barrier(primitive, false);
    }

    pub(crate) fn insert_barrier_primitive(&mut self, primitive: impl Into<Primitive>) {
        self.insert_primitive_with_barrier(primitive, true);
    }

    fn insert_primitive_with_barrier(
        &mut self,
        primitive: impl Into<Primitive>,
        force_barrier: bool,
    ) {
        let mut primitive = primitive.into();
        if let Some((anchor, scale)) = self.paint_scale {
            scale_primitive(&mut primitive, anchor, scale);
        }
        let effective_bounds = match &primitive {
            Primitive::MonochromeSprite(sprite) => crate::fast::layers::scene::transformed_bounds(
                sprite.bounds,
                &sprite.transformation,
            ),
            Primitive::SubpixelSprite(sprite) => crate::fast::layers::scene::transformed_bounds(
                sprite.bounds,
                &sprite.transformation,
            ),
            _ => *primitive.bounds(),
        };
        let clipped_bounds = effective_bounds.intersect(&primitive.content_mask().bounds);

        if clipped_bounds.is_empty() {
            return;
        }

        // Blur and barrier-containing clip groups read earlier pixels; treat them as
        // barriers even inside a batching layer so future neighbors cannot sneak in.
        let order = if force_barrier || matches!(primitive, Primitive::BackdropBlur(_)) {
            let minimum = self.minimum_order.max(self.maximum_order + 1);
            let order = self
                .primitive_bounds
                .insert_with_min_order(clipped_bounds, minimum);
            self.minimum_order = order + 1;
            order
        } else {
            self.layer_stack.last().copied().map_or_else(
                || {
                    self.primitive_bounds
                        .insert_with_min_order(clipped_bounds, self.minimum_order)
                },
                |order| order.max(self.minimum_order),
            )
        };
        self.maximum_order = self.maximum_order.max(order);
        match &mut primitive {
            Primitive::BackdropBlur(blur) => {
                blur.order = order;
                self.backdrop_blurs.push(*blur);
            }
            Primitive::Shadow(shadow) => {
                shadow.order = order;
                self.shadows.push(*shadow);
            }
            Primitive::Quad(quad) => {
                quad.order = order;
                self.quads.push(*quad);
            }
            Primitive::Path(path) => {
                path.order = order;
                path.id = PathId(self.paths.len());
                self.paths.push(path.clone());
            }
            Primitive::Underline(underline) => {
                underline.order = order;
                self.underlines.push(*underline);
            }
            Primitive::MonochromeSprite(sprite) => {
                sprite.order = order;
                self.monochrome_sprites.push(*sprite);
            }
            Primitive::SubpixelSprite(sprite) => {
                sprite.order = order;
                self.subpixel_sprites.push(*sprite);
            }
            Primitive::PolychromeSprite(sprite) => {
                sprite.order = order;
                self.polychrome_sprites.push(*sprite);
            }
            Primitive::Surface(surface) => {
                surface.order = order;
                self.surfaces.push(surface.clone());
            }
        }
        self.paint_operations
            .push(PaintOperation::Primitive(primitive));
    }

    pub fn replay(&mut self, range: Range<usize>, prev_scene: &Scene) {
        crate::fast::layers::paint::replay_layers(self, range.clone(), prev_scene);
        for operation in &prev_scene.paint_operations[range] {
            match operation {
                PaintOperation::Primitive(primitive) => self.insert_primitive(primitive.clone()),
                PaintOperation::StartLayer(bounds) => self.push_layer(*bounds),
                PaintOperation::EndLayer => self.pop_layer(),
                PaintOperation::StartRoundedClip(clip, scale) => {
                    self.push_rounded_clip(clip, *scale)
                }
                PaintOperation::EndRoundedClip => self.pop_rounded_clip(),
                PaintOperation::FastRoundedClip(fast_clip) => {
                    crate::fast::rounded_clip::record(self, *fast_clip)
                }
            }
        }
    }

    pub fn finish(&mut self) {
        if self.fast_rounded_clip.compiled {
            self.backdrop_blurs.sort_by_key(|blur| blur.order);
            crate::fast::scene::sort_in_drawing_order(self);
            return;
        }
        if self.fast_rounded_clip.scopes.is_empty() {
            self.finish_rounded_clips();
        } else {
            let (resolved, original) = self.take_coalesced_rounded_clip_operations();
            crate::fast::rounded_clip_scene::compile_operations(self, resolved, original);
        }
        self.backdrop_blurs.sort_by_key(|blur| blur.order);
        crate::fast::scene::sort_in_drawing_order(self);
    }

    pub fn clip_group_scene(&self, texture_id: crate::AtlasTextureId) -> Option<&Scene> {
        if texture_id.index < 0xF100_0000 {
            return None;
        }
        let key = texture_id.index - 0xF000_0000;
        self.layers
            .frames
            .iter()
            .find(|frame| frame.key.0 == key && frame.tile_size == 0)
            .and_then(|frame| frame.content.scene())
    }

    pub fn has_nested_clip_groups(&self) -> bool {
        self.layers
            .frames
            .iter()
            .any(|frame| frame.tile_size == 0 && frame.key.0 != u32::MAX)
    }

    pub fn has_backdrop_effects(&self) -> bool {
        if !self.backdrop_blurs.is_empty() || !self.rounded_clips.is_empty() {
            return true;
        }
        self.layers.frames.iter().any(|frame| {
            frame.tile_size == 0
                && frame.key.0 != u32::MAX
                && frame
                    .content
                    .scene()
                    .is_some_and(Scene::has_backdrop_effects)
        })
    }

    pub fn collect_backdrop_effects(
        &self,
        blurs: &mut Vec<BackdropBlur>,
        clips: &mut Vec<RoundedClipBoundary>,
    ) {
        if !self.has_nested_clip_groups() {
            blurs.extend_from_slice(&self.backdrop_blurs);
            clips.extend_from_slice(&self.rounded_clips);
            return;
        }
        for batch in self.batches() {
            match batch {
                PrimitiveBatch::BackdropBlurs(range) => {
                    blurs.extend_from_slice(&self.backdrop_blurs[range]);
                }
                PrimitiveBatch::RoundedClips(range) => {
                    clips.extend_from_slice(&self.rounded_clips[range]);
                }
                PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                    if let Some(child) = self.clip_group_scene(texture_id) {
                        for _ in range {
                            child.collect_backdrop_effects(blurs, clips);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub fn all_backdrop_blurs(&self) -> Vec<BackdropBlur> {
        if !self.has_nested_clip_groups() {
            return self.backdrop_blurs.clone();
        }
        let mut blurs = Vec::new();
        let mut clips = Vec::new();
        self.collect_backdrop_effects(&mut blurs, &mut clips);
        blurs
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn test_painted_primitives(&self) -> (Vec<Quad>, Vec<Underline>, Vec<BackdropBlur>) {
        if !self.has_nested_clip_groups() {
            return (
                self.quads.clone(),
                self.underlines.clone(),
                self.backdrop_blurs.clone(),
            );
        }
        let mut quads = Vec::new();
        let mut underlines = Vec::new();
        let mut blurs = Vec::new();
        let mut next_order = 0;
        self.collect_test_primitives(&mut quads, &mut underlines, &mut blurs, &mut next_order);
        (quads, underlines, blurs)
    }

    #[cfg(any(test, feature = "test-support"))]
    fn collect_test_primitives(
        &self,
        quads: &mut Vec<Quad>,
        underlines: &mut Vec<Underline>,
        blurs: &mut Vec<BackdropBlur>,
        next_order: &mut u32,
    ) {
        fn advance(local: u32, prev_local: &mut Option<u32>, next_order: &mut u32) -> u32 {
            if *prev_local != Some(local) {
                *prev_local = Some(local);
                *next_order += 1;
            }
            *next_order
        }

        let mut prev_local = None;
        for batch in self.batches() {
            match batch {
                PrimitiveBatch::RoundedClips(range) => {
                    for clip in &self.rounded_clips[range] {
                        advance(clip.order, &mut prev_local, next_order);
                    }
                }
                PrimitiveBatch::BackdropBlurs(range) => {
                    for blur in &self.backdrop_blurs[range] {
                        let mut blur = blur.clone();
                        blur.order = advance(blur.order, &mut prev_local, next_order);
                        blurs.push(blur);
                    }
                }
                PrimitiveBatch::Shadows(range) => {
                    for shadow in &self.shadows[range] {
                        advance(shadow.order, &mut prev_local, next_order);
                    }
                }
                PrimitiveBatch::Quads(range) => {
                    for quad in &self.quads[range] {
                        let mut quad = quad.clone();
                        quad.order = advance(quad.order, &mut prev_local, next_order);
                        quads.push(quad);
                    }
                }
                PrimitiveBatch::Paths(range) => {
                    for path in &self.paths[range] {
                        advance(path.order, &mut prev_local, next_order);
                    }
                }
                PrimitiveBatch::Underlines(range) => {
                    for underline in &self.underlines[range] {
                        let mut underline = underline.clone();
                        underline.order = advance(underline.order, &mut prev_local, next_order);
                        underlines.push(underline);
                    }
                }
                PrimitiveBatch::MonochromeSprites { range, .. } => {
                    for sprite in &self.monochrome_sprites[range] {
                        advance(sprite.order, &mut prev_local, next_order);
                    }
                }
                PrimitiveBatch::SubpixelSprites { range, .. } => {
                    for sprite in &self.subpixel_sprites[range] {
                        advance(sprite.order, &mut prev_local, next_order);
                    }
                }
                PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                    if let Some(child) = self.clip_group_scene(texture_id) {
                        for sprite in &self.polychrome_sprites[range] {
                            advance(sprite.order, &mut prev_local, next_order);
                            child.collect_test_primitives(quads, underlines, blurs, next_order);
                        }
                    } else {
                        for sprite in &self.polychrome_sprites[range] {
                            advance(sprite.order, &mut prev_local, next_order);
                        }
                    }
                }
                PrimitiveBatch::Surfaces(range) => {
                    for surface in &self.surfaces[range] {
                        advance(surface.order, &mut prev_local, next_order);
                    }
                }
            }
        }
    }

    #[cfg_attr(
        all(
            any(target_os = "linux", target_os = "freebsd"),
            not(any(feature = "x11", feature = "wayland"))
        ),
        allow(dead_code)
    )]
    pub fn batches(&self) -> impl Iterator<Item = PrimitiveBatch> + '_ {
        BatchIterator {
            rounded_clips_start: 0,
            rounded_clips_iter: self.rounded_clips.iter().peekable(),
            backdrop_blurs_start: 0,
            backdrop_blurs_iter: self.backdrop_blurs.iter().peekable(),
            shadows_start: 0,
            shadows_iter: self.shadows.iter().peekable(),
            quads_start: 0,
            quads_iter: self.quads.iter().peekable(),
            paths_start: 0,
            paths_iter: self.paths.iter().peekable(),
            underlines_start: 0,
            underlines_iter: self.underlines.iter().peekable(),
            monochrome_sprites_start: 0,
            monochrome_sprites_iter: self.monochrome_sprites.iter().peekable(),
            subpixel_sprites_start: 0,
            subpixel_sprites_iter: self.subpixel_sprites.iter().peekable(),
            polychrome_sprites_start: 0,
            polychrome_sprites_iter: self.polychrome_sprites.iter().peekable(),
            surfaces_start: 0,
            surfaces_iter: self.surfaces.iter().peekable(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Default)]
#[cfg_attr(
    all(
        any(target_os = "linux", target_os = "freebsd"),
        not(any(feature = "x11", feature = "wayland"))
    ),
    allow(dead_code)
)]
pub(crate) enum PrimitiveKind {
    RoundedClip,
    BackdropBlur,
    Shadow,
    #[default]
    Quad,
    Path,
    Underline,
    MonochromeSprite,
    SubpixelSprite,
    PolychromeSprite,
    Surface,
}

#[derive(Clone)]
pub(crate) enum PaintOperation {
    Primitive(Primitive),
    StartLayer(Bounds<ScaledPixels>),
    EndLayer,
    StartRoundedClip(RoundedClip, f32),
    EndRoundedClip,
    FastRoundedClip(crate::fast::rounded_clip::ClipOperation),
}

#[derive(Clone)]
#[expect(missing_docs)]
pub enum Primitive {
    BackdropBlur(BackdropBlur),
    Shadow(Shadow),
    Quad(Quad),
    Path(Path<ScaledPixels>),
    Underline(Underline),
    MonochromeSprite(MonochromeSprite),
    SubpixelSprite(SubpixelSprite),
    PolychromeSprite(PolychromeSprite),
    Surface(PaintSurface),
}

#[expect(missing_docs)]
impl Primitive {
    pub fn bounds(&self) -> &Bounds<ScaledPixels> {
        match self {
            Primitive::BackdropBlur(blur) => &blur.bounds,
            Primitive::Shadow(shadow) => &shadow.bounds,
            Primitive::Quad(quad) => &quad.bounds,
            Primitive::Path(path) => &path.bounds,
            Primitive::Underline(underline) => &underline.bounds,
            Primitive::MonochromeSprite(sprite) => &sprite.bounds,
            Primitive::SubpixelSprite(sprite) => &sprite.bounds,
            Primitive::PolychromeSprite(sprite) => &sprite.bounds,
            Primitive::Surface(surface) => &surface.bounds,
        }
    }

    pub fn content_mask(&self) -> &ContentMask<ScaledPixels> {
        match self {
            Primitive::BackdropBlur(blur) => &blur.content_mask,
            Primitive::Shadow(shadow) => &shadow.content_mask,
            Primitive::Quad(quad) => &quad.content_mask,
            Primitive::Path(path) => &path.content_mask,
            Primitive::Underline(underline) => &underline.content_mask,
            Primitive::MonochromeSprite(sprite) => &sprite.content_mask,
            Primitive::SubpixelSprite(sprite) => &sprite.content_mask,
            Primitive::PolychromeSprite(sprite) => &sprite.content_mask,
            Primitive::Surface(surface) => &surface.content_mask,
        }
    }
}

fn scale_point(
    pt: crate::Point<ScaledPixels>,
    anchor: crate::Point<ScaledPixels>,
    s: f32,
) -> crate::Point<ScaledPixels> {
    crate::point(
        ScaledPixels(anchor.x.0 + (pt.x.0 - anchor.x.0) * s),
        ScaledPixels(anchor.y.0 + (pt.y.0 - anchor.y.0) * s),
    )
}

fn scale_bounds(
    bounds: Bounds<ScaledPixels>,
    anchor: crate::Point<ScaledPixels>,
    s: f32,
) -> Bounds<ScaledPixels> {
    Bounds {
        origin: scale_point(bounds.origin, anchor, s),
        size: crate::size(
            ScaledPixels(bounds.size.width.0 * s),
            ScaledPixels(bounds.size.height.0 * s),
        ),
    }
}

fn scale_corners(c: crate::Corners<ScaledPixels>, s: f32) -> crate::Corners<ScaledPixels> {
    crate::Corners {
        top_left: ScaledPixels(c.top_left.0 * s),
        top_right: ScaledPixels(c.top_right.0 * s),
        bottom_right: ScaledPixels(c.bottom_right.0 * s),
        bottom_left: ScaledPixels(c.bottom_left.0 * s),
    }
}

fn scale_edges(e: crate::Edges<ScaledPixels>, s: f32) -> crate::Edges<ScaledPixels> {
    crate::Edges {
        top: ScaledPixels(e.top.0 * s),
        right: ScaledPixels(e.right.0 * s),
        bottom: ScaledPixels(e.bottom.0 * s),
        left: ScaledPixels(e.left.0 * s),
    }
}

fn scale_primitive(
    primitive: &mut Primitive,
    anchor: crate::Point<ScaledPixels>,
    s: f32,
) {
    if (s - 1.0).abs() <= 1e-4 {
        return;
    }
    let scale_matrix = TransformationMatrix {
        rotation_scale: [[s, 0.0], [0.0, s]],
        translation: [anchor.x.0 * (1.0 - s), anchor.y.0 * (1.0 - s)],
    };
    match primitive {
        Primitive::BackdropBlur(blur) => {
            blur.bounds = scale_bounds(blur.bounds, anchor, s);
            blur.content_mask.bounds = scale_bounds(blur.content_mask.bounds, anchor, s);
            blur.corner_radii = scale_corners(blur.corner_radii, s);
            blur.sigma = ScaledPixels(blur.sigma.0 * s);
            blur.feather = ScaledPixels(blur.feather.0 * s);
        }
        Primitive::Shadow(shadow) => {
            shadow.bounds = scale_bounds(shadow.bounds, anchor, s);
            shadow.element_bounds = scale_bounds(shadow.element_bounds, anchor, s);
            shadow.content_mask.bounds = scale_bounds(shadow.content_mask.bounds, anchor, s);
            shadow.corner_radii = scale_corners(shadow.corner_radii, s);
            shadow.element_corner_radii = scale_corners(shadow.element_corner_radii, s);
            shadow.blur_radius = ScaledPixels(shadow.blur_radius.0 * s);
        }
        Primitive::Quad(quad) => {
            quad.bounds = scale_bounds(quad.bounds, anchor, s);
            quad.content_mask.bounds = scale_bounds(quad.content_mask.bounds, anchor, s);
            quad.corner_radii = scale_corners(quad.corner_radii, s);
            quad.border_widths = scale_edges(quad.border_widths, s);
        }
        Primitive::Path(path) => {
            path.bounds = scale_bounds(path.bounds, anchor, s);
            path.content_mask.bounds = scale_bounds(path.content_mask.bounds, anchor, s);
            for v in &mut path.vertices {
                v.xy_position = scale_point(v.xy_position, anchor, s);
                if !v.content_mask.bounds.is_empty() {
                    v.content_mask.bounds = scale_bounds(v.content_mask.bounds, anchor, s);
                }
            }
        }
        Primitive::Underline(underline) => {
            underline.bounds = scale_bounds(underline.bounds, anchor, s);
            underline.content_mask.bounds = scale_bounds(underline.content_mask.bounds, anchor, s);
            underline.thickness = ScaledPixels(underline.thickness.0 * s);
        }
        Primitive::MonochromeSprite(sprite) => {
            sprite.content_mask.bounds = scale_bounds(sprite.content_mask.bounds, anchor, s);
            sprite.transformation = scale_matrix.compose(sprite.transformation);
        }
        Primitive::SubpixelSprite(sprite) => {
            sprite.content_mask.bounds = scale_bounds(sprite.content_mask.bounds, anchor, s);
            sprite.transformation = scale_matrix.compose(sprite.transformation);
        }
        Primitive::PolychromeSprite(sprite) => {
            sprite.bounds = scale_bounds(sprite.bounds, anchor, s);
            sprite.content_mask.bounds = scale_bounds(sprite.content_mask.bounds, anchor, s);
            sprite.corner_radii = scale_corners(sprite.corner_radii, s);
        }
        Primitive::Surface(surface) => {
            surface.bounds = scale_bounds(surface.bounds, anchor, s);
            surface.content_mask.bounds = scale_bounds(surface.content_mask.bounds, anchor, s);
        }
    }
}
