//! Transport rounded clip groups through the existing renderer layer graph.
//! No public primitive or ContentMask layout changes. Texture ids in
//! 0xF1000000.. identify clip groups, not atlas sprites or scroll tiles. Such a
//! group's LayerFrame has tile_size=0 and contains its drawable scene plus
//! a geometry LayerFrame (key u32::MAX). Horizontal radii are on the group
//! sprite and vertical radii occupy that frame's background RGBA, in
//! TL/TR/BR/BL order. This frame is metadata and is never composited.
//! Renderers evaluate the independent padding edges in colour fragments;
//! rounded groups do not allocate intermediate render targets.

use std::mem;

use crate::fast::rounded_clip::{ClipOperation, Shape};
use crate::{
    AtlasTextureId, AtlasTextureKind, AtlasTile, ContentMask, LayerContent, LayerFrame, LayerKey,
    PolychromeSprite, Rgba, RoundedClipBoundary, Scene, TileId, scene::PaintOperation,
};

const CLIP_TEXTURE_BASE: u32 = 0xF100_0000;
const GEOMETRY_KEY: LayerKey = LayerKey(u32::MAX);

/// Materialize private paint scopes as existing, renderer-readable layer
/// objects alongside any backdrop blurs or explicit `RoundedClip` boundaries.
/// Preserves the original operation stream for retained paint ranges.
pub(crate) fn compile_operations(
    scene: &mut Scene,
    resolved: Option<Vec<PaintOperation>>,
    original: Vec<PaintOperation>,
) {
    if scene.fast_rounded_clip.scopes.is_empty() || scene.fast_rounded_clip.compiled {
        scene.paint_operations = original;
        return;
    }
    let operations = resolved.as_deref().unwrap_or(&original);
    let layers: Vec<LayerFrame> = scene
        .layers
        .frames
        .iter()
        .filter(|frame| frame.tile_size != 0)
        .cloned()
        .collect();
    let new_scene = || {
        let mut frame_scene = Scene::default();
        frame_scene.layers.frames = layers.clone();
        frame_scene
    };
    struct StackFrame {
        scene: Scene,
        clip_stack: Vec<RoundedClipBoundary>,
    }
    let mut stack = vec![StackFrame {
        scene: new_scene(),
        clip_stack: Vec::new(),
    }];
    let mut shapes = Vec::new();
    let mut redundant = Vec::new();
    for operation in operations {
        match operation {
            PaintOperation::FastRoundedClip(ClipOperation::Begin(shape)) => {
                let already_active = shapes.contains(shape);
                redundant.push(already_active);
                shapes.push(*shape);
                if !already_active {
                    stack.push(StackFrame {
                        scene: new_scene(),
                        clip_stack: Vec::new(),
                    });
                }
            }
            PaintOperation::FastRoundedClip(ClipOperation::End) => {
                let shape = shapes.pop().expect("balanced rounded clips");
                if redundant.pop().expect("rounded clip ownership") {
                    continue;
                }
                let mut child = stack.pop().expect("rounded clip scene");
                assert!(
                    child.clip_stack.is_empty(),
                    "balanced rounded clip inside fast rounded clip"
                );
                if child.scene.is_empty() {
                    continue;
                }
                child.scene.layers.frames.push(geometry(shape));
                child.scene.backdrop_blurs.sort_by_key(|blur| blur.order);
                crate::fast::scene::sort_in_drawing_order(&mut child.scene);
                let has_barriers = child.scene.has_backdrop_effects();
                let parent = &mut stack.last_mut().expect("parent rounded clip scene").scene;
                let key = LayerKey(0x0100_0000 + parent.layers.frames.len() as u32);
                parent.layers.frames.push(LayerFrame {
                    key,
                    generation: 0,
                    background: Rgba::default(),
                    tile_size: 0,
                    content: LayerContent::from(child.scene),
                    dirty_tiles: Vec::new(),
                });
                let sprite = PolychromeSprite {
                    order: 0,
                    pad: 0,
                    grayscale: false.into(),
                    opacity: 1.,
                    bounds: shape.bounds,
                    content_mask: ContentMask {
                        bounds: shape.bounds,
                    },
                    corner_radii: shape.radii.map(|radius| radius.width),
                    tile: AtlasTile {
                        texture_id: AtlasTextureId {
                            index: CLIP_TEXTURE_BASE + key.0 - 0x0100_0000,
                            kind: AtlasTextureKind::Polychrome,
                        },
                        tile_id: TileId(0),
                        padding: 0,
                        bounds: Default::default(),
                    },
                };
                if has_barriers {
                    parent.insert_barrier_primitive(sprite);
                } else {
                    parent.insert_primitive(sprite);
                }
            }
            PaintOperation::Primitive(primitive) => stack
                .last_mut()
                .unwrap()
                .scene
                .insert_primitive(primitive.clone()),
            PaintOperation::StartLayer(bounds) => {
                stack.last_mut().unwrap().scene.push_layer(*bounds)
            }
            PaintOperation::EndLayer => stack.last_mut().unwrap().scene.pop_layer(),
            PaintOperation::StartRoundedClip(clip, scale) => {
                let top = stack.last_mut().unwrap();
                let boundary = RoundedClipBoundary {
                    order: 0,
                    bounds: clip.bounds.scale(*scale),
                    radii: clip.radii.scale(*scale),
                    begin: true,
                };
                top.scene.insert_clip_boundary(boundary);
                top.clip_stack.push(boundary);
            }
            PaintOperation::EndRoundedClip => {
                let top = stack.last_mut().unwrap();
                let boundary = top.clip_stack.pop().expect("balanced rounded clip");
                top.scene.insert_clip_boundary(RoundedClipBoundary {
                    begin: false,
                    ..boundary
                });
            }
        }
    }
    assert!(
        shapes.is_empty() && stack.len() == 1,
        "balanced rounded clips"
    );
    let root = stack.pop().unwrap();
    assert!(root.clip_stack.is_empty(), "balanced rounded clip");
    let mut compiled = root.scene;
    compiled.paint_operations = original;
    compiled.fast_rounded_clip = mem::take(&mut scene.fast_rounded_clip);
    compiled.fast_rounded_clip.compiled = true;
    compiled.sort_scratch = mem::take(&mut scene.sort_scratch);
    *scene = compiled;
}

fn geometry(shape: Shape) -> LayerFrame {
    let r = shape.radii;
    LayerFrame {
        key: GEOMETRY_KEY,
        generation: 0,
        // Private analytic geometry: horizontal radii are on the group sprite;
        // this non-composited frame carries the corresponding vertical radii.
        background: Rgba {
            r: r.top_left.height.0,
            g: r.top_right.height.0,
            b: r.bottom_right.height.0,
            a: r.bottom_left.height.0,
        },
        tile_size: 0,
        content: Scene::default().into(),
        dirty_tiles: Vec::new(),
    }
}
