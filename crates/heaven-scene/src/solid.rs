//! What nobody can walk or look through: the triangles of everything that stands in a place, in boxes inside boxes.
//!
//! Every shape is read when somebody first comes near it. A city has ten million triangles, and nobody ever touches most of them.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU32, Ordering},
    },
};

use bytemuck::{Pod, Zeroable};
use glam::{Affine3A, Vec2, Vec3, Vec3Swizzles, vec2, vec3};
use rayon::prelude::*;

/// Steeper than this, about 45 degrees, is a wall and no floor.
const FLOOR: f32 = 0.707;
/// Things in the last box.
const FEW: usize = 4;
/// Minimum triangles before a solid BVH is persisted to disk cache.
const SOLID_CACHE_MIN_TRIS: usize = 1024;
const SOLID_CACHE_MAGIC: &str = "solid_bvh_v1";

pub type Triangle = [Vec3; 3];

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Node {
    low: Vec3,
    /// The first of its things, or of its two boxes.
    first: u32,
    high: Vec3,
    /// 0 for a box with two boxes in it.
    count: u32,
}

/// Boxes inside boxes over a list of things.
#[derive(Clone, Debug, Default)]
struct Tree {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

fn around(boxes: &[(Vec3, Vec3)], order: &[u32]) -> (Vec3, Vec3) {
    order.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), it| (low.min(boxes[*it as usize].0), high.max(boxes[*it as usize].1)))
}

fn build_seq(boxes: &[(Vec3, Vec3)], order: &mut [u32], base: usize, nodes: &mut Vec<Node>) {
    let empty = Node::default();
    let root = nodes.len();
    nodes.push(empty);
    let mut left = vec![(root, 0usize, order.len())];
    while let Some((node, from, until)) = left.pop() {
        let own = &mut order[from..until];
        let (low, high) = around(boxes, own);
        if own.len() <= FEW {
            nodes[node] = Node { low, high, first: (base + from) as u32, count: own.len() as u32 };
            continue;
        }
        let size = high - low;
        let axis = if size.x >= size.y && size.x >= size.z {
            0
        } else if size.y >= size.z {
            1
        } else {
            2
        };
        let middle = |it: u32| boxes[it as usize].0[axis] + boxes[it as usize].1[axis];
        let half = own.len() / 2;
        own.select_nth_unstable_by(half, |a, b| middle(*a).total_cmp(&middle(*b)));
        let first = nodes.len();
        nodes[node] = Node { low, high, first: first as u32, count: 0 };
        nodes.extend([empty; 2]);
        left.push((first, from, from + half));
        left.push((first + 1, from + half, until));
    }
}

fn build_par(boxes: &[(Vec3, Vec3)], order: &mut [u32], base: usize) -> Vec<Node> {
    if order.len() <= 16_384 {
        let mut nodes = Vec::with_capacity(order.len() / 2 + 1);
        build_seq(boxes, order, base, &mut nodes);
        return nodes;
    }
    let (low, high) = around(boxes, order);
    let size = high - low;
    let axis = if size.x >= size.y && size.x >= size.z {
        0
    } else if size.y >= size.z {
        1
    } else {
        2
    };
    let middle = |it: u32| boxes[it as usize].0[axis] + boxes[it as usize].1[axis];
    let half = order.len() / 2;
    order.select_nth_unstable_by(half, |a, b| middle(*a).total_cmp(&middle(*b)));
    let (left_ord, right_ord) = order.split_at_mut(half);
    let (mut left_nodes, mut right_nodes) = rayon::join(|| build_par(boxes, left_ord, base), || build_par(boxes, right_ord, base + half));
    let left_len = left_nodes.len();
    for node in &mut left_nodes {
        if node.count == 0 {
            node.first += 2;
        }
    }
    let right_shift = (left_len + 1) as u32;
    for node in &mut right_nodes {
        if node.count == 0 {
            node.first += right_shift;
        }
    }
    let mut out = Vec::with_capacity(1 + left_len + right_nodes.len());
    out.push(Node { low, high, first: 1, count: 0 });
    out.push(left_nodes[0]);
    out.push(right_nodes[0]);
    out.extend_from_slice(&left_nodes[1..]);
    out.extend_from_slice(&right_nodes[1..]);
    out
}

fn near_nodes(nodes: &[Node], order: Option<&[u32]>, low: Vec3, high: Vec3, mut each: impl FnMut(usize)) {
    let mut left = [0u32; 64];
    let mut count = usize::from(!nodes.is_empty());
    while count > 0 {
        count -= 1;
        let node = &nodes[left[count] as usize];
        if node.low.cmpgt(high).any() || node.high.cmplt(low).any() {
            continue;
        }
        if node.count == 0 {
            (left[count], left[count + 1]) = (node.first, node.first + 1);
            count += 2;
        } else {
            let range = node.first as usize..(node.first + node.count) as usize;
            if let Some(order) = order {
                order[range].iter().for_each(|it| each(*it as usize));
            } else {
                range.for_each(&mut each);
            }
        }
    }
}

fn along_nodes(nodes: &[Node], order: Option<&[u32]>, from: Vec3, way: Vec3, most: &mut f32, mut each: impl FnMut(usize, &mut f32)) {
    let back = way.map(|it| if it.abs() < 1e-9 { 1e9_f32.copysign(it) } else { it.recip() });
    let enters = |node: &Node, most: f32| {
        let (a, b) = ((node.low - from) * back, (node.high - from) * back);
        let (near, far) = (a.min(b).max_element().max(0.0), a.max(b).min_element().min(most));
        (near <= far).then_some(near)
    };
    let mut left = [0u32; 64];
    let mut count = usize::from(!nodes.is_empty());
    while count > 0 {
        count -= 1;
        let node = &nodes[left[count] as usize];
        if enters(node, *most).is_none() {
            continue;
        }
        if node.count > 0 {
            let range = node.first as usize..(node.first + node.count) as usize;
            if let Some(order) = order {
                order[range].iter().for_each(|it| each(*it as usize, most));
            } else {
                for idx in range {
                    each(idx, most);
                }
            }
            continue;
        }
        // The nearer one first, so that the other can often be left alone.
        let two = [node.first, node.first + 1].map(|it| (enters(&nodes[it as usize], *most), it));
        let turned = matches!((two[0].0, two[1].0), (Some(a), Some(b)) if a < b);
        for (enters, node) in if turned { [two[1], two[0]] } else { two } {
            if enters.is_some() {
                left[count] = node;
                count += 1;
            }
        }
    }
}

fn bvh_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(2, 8));
        rayon::ThreadPoolBuilder::new().num_threads(threads).thread_name(|i| format!("heaven-bvh-{i}")).build().ok()
    })
    .as_ref()
}

impl Tree {
    fn new(boxes: &[(Vec3, Vec3)]) -> Self {
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        if boxes.is_empty() {
            return Self { nodes: Vec::new(), order };
        }
        // Build large BVHs on a dedicated pool. When called from a Rayon worker (e.g. parallel
        // footprint sampling holding Slot's OnceLock), wait on a plain blocking channel instead
        // of `ThreadPool::install` so Rayon cannot steal tasks from the caller's pool and
        // re-enter the same OnceLock.
        if boxes.len() > 16_384
            && let Some(pool) = bvh_pool()
        {
            if rayon::current_thread_index().is_some() {
                let owned_boxes = boxes.to_vec();
                let (tx, rx) = std::sync::mpsc::sync_channel(1);
                pool.spawn(move || {
                    let mut order = order;
                    let nodes = build_par(&owned_boxes, &mut order, 0);
                    let _ = tx.send((nodes, order));
                });
                if let Ok((nodes, order)) = rx.recv() {
                    return Self { nodes, order };
                }
                let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
                let mut nodes = Vec::with_capacity(order.len() / 2 + 1);
                build_seq(boxes, &mut order, 0, &mut nodes);
                return Self { nodes, order };
            }
            let nodes = pool.install(|| build_par(boxes, &mut order, 0));
            return Self { nodes, order };
        }
        let mut nodes = Vec::with_capacity(order.len() / 2 + 1);
        build_seq(boxes, &mut order, 0, &mut nodes);
        Self { nodes, order }
    }

    /// Everything whose box may touch this one.
    fn near(&self, low: Vec3, high: Vec3, each: impl FnMut(usize)) {
        near_nodes(&self.nodes, Some(&self.order), low, high, each);
    }

    /// Everything a straight way may touch before `most`, which gets nearer with everything that `each` finds.
    fn along(&self, from: Vec3, way: Vec3, most: &mut f32, each: impl FnMut(usize, &mut f32)) {
        along_nodes(&self.nodes, Some(&self.order), from, way, most, each);
    }
}

#[derive(Clone)]
enum ShapeData {
    Owned { nodes: Vec<Node>, triangles: Vec<Triangle> },
    Mapped(Arc<heaven_asset::blob::Blobs>),
}

impl Default for ShapeData {
    fn default() -> Self {
        Self::Owned { nodes: Vec::new(), triangles: Vec::new() }
    }
}

impl std::fmt::Debug for ShapeData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Owned { nodes, triangles } => f.debug_struct("Owned").field("nodes", &nodes.len()).field("triangles", &triangles.len()).finish(),
            Self::Mapped(blobs) => f.debug_struct("Mapped").field("kind", &blobs.kind()).finish(),
        }
    }
}

/// The triangles of one mesh, on its own axes.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    data: ShapeData,
    pub low: Vec3,
    pub high: Vec3,
}

impl Shape {
    pub fn new(mut triangles: Vec<Triangle>) -> Self {
        triangles.retain(|it| it.iter().all(|at| at.is_finite()));
        let boxes: Vec<_> = triangles.iter().map(|[a, b, c]| (a.min(*b).min(*c), a.max(*b).max(*c))).collect();
        let tree = Tree::new(&boxes);
        let (low, high) = tree.nodes.first().map_or((Vec3::ZERO, Vec3::ZERO), |it| (it.low, it.high));
        // Neighbours lie next to each other, so that a look at a box reads one stretch of memory.
        let triangles = tree.order.iter().map(|it| triangles[*it as usize]).collect();
        Self { data: ShapeData::Owned { nodes: tree.nodes, triangles }, low, high }
    }

    fn nodes(&self) -> &[Node] {
        match &self.data {
            ShapeData::Owned { nodes, .. } => nodes,
            ShapeData::Mapped(blobs) => blobs.get::<Node>("nodes").expect("validated solid cache nodes"),
        }
    }

    fn triangles(&self) -> &[Triangle] {
        match &self.data {
            ShapeData::Owned { triangles, .. } => triangles,
            ShapeData::Mapped(blobs) => blobs.get::<Triangle>("triangles").expect("validated solid cache triangles"),
        }
    }

    fn near(&self, low: Vec3, high: Vec3, each: impl FnMut(usize)) {
        near_nodes(self.nodes(), None, low, high, each);
    }

    fn along(&self, from: Vec3, way: Vec3, most: &mut f32, each: impl FnMut(usize, &mut f32)) {
        along_nodes(self.nodes(), None, from, way, most, each);
    }

    /// A box by its middle and its whole size.
    pub fn block(at: Vec3, size: Vec3) -> Vec<Triangle> {
        let corner = |index: usize| {
            at + size / 2.0 * vec3(if index & 1 > 0 { 1.0 } else { -1.0 }, if index & 2 > 0 { 1.0 } else { -1.0 }, if index & 4 > 0 { 1.0 } else { -1.0 })
        };
        [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]]
            .iter()
            .flat_map(|[a, b, c, d]| [[corner(*a), corner(*b), corner(*c)], [corner(*a), corner(*c), corner(*d)]])
            .collect()
    }
}

/// Reads the triangles of a mesh by its name.
pub type Fetch = Arc<dyn Fn(&str) -> Option<Vec<Triangle>> + Send + Sync>;

/// The file that a mesh comes from and its stamp. An edited file has another stamp, so it is another source.
pub(crate) type Source = (PathBuf, String);
/// Says where a mesh comes from, or none for one that no other place may have.
pub(crate) type Origin = Arc<dyn Fn(&str) -> Option<Source> + Send + Sync>;

/// The triangles of a mesh, as soon as somebody came near it. Whoever asks for them while another reads them waits for those.
#[derive(Default)]
struct Slot {
    shape: OnceLock<Shape>,
    source: Option<Source>,
    /// Set if fetching failed or its resolved origin/stamp changed around fetch.
    tainted: AtomicBool,
}

/// The slots of every place that is open, by their source.
///
/// It only holds them weakly. The places of a scene are open together, and the next one opens while the player still stands in the
/// last, so a shape goes from one to the other without anybody who keeps it. What no place has any more leaves memory with the last
/// one that had it, and nobody has to say when a scene is over.
#[derive(Default)]
struct Slots {
    all: HashMap<Source, Weak<Slot>>,
    /// Names of what is gone are swept out when there are this many.
    sweep: usize,
}

static SLOTS: Mutex<Option<Slots>> = Mutex::new(None);

fn slots<T>(work: impl FnOnce(&mut Slots) -> T) -> T {
    work(SLOTS.lock().unwrap_or_else(|it| it.into_inner()).get_or_insert_default())
}

impl Slots {
    fn of(&mut self, source: Source) -> Arc<Slot> {
        if let Some(known) = self.all.get(&source).and_then(Weak::upgrade) {
            return known;
        }
        if self.all.len() >= self.sweep {
            self.all.retain(|_, it| it.strong_count() > 0);
            self.sweep = (2 * self.all.len()).max(256);
        }
        let made = Arc::new(Slot { shape: OnceLock::new(), source: Some(source.clone()), tainted: AtomicBool::new(false) });
        self.all.insert(source, Arc::downgrade(&made));
        made
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct SolidCacheHeader {
    low: [f32; 3],
    high: [f32; 3],
}

fn solid_cache_path(source: &Source) -> PathBuf {
    let mut h = DefaultHasher::new();
    SOLID_CACHE_MAGIC.hash(&mut h);
    source.0.hash(&mut h);
    source.1.hash(&mut h);
    crate::derived_cache_root().join(format!("solids/{:016x}.heav", h.finish()))
}

fn save_solid_cache(path: &Path, shape: &Shape) -> anyhow::Result<()> {
    let mut writer = heaven_asset::blob::Writer::default();
    writer.put("nodes", "u32x8", shape.nodes());
    writer.put("triangles", "f32x9", shape.triangles());
    writer.save(path, SOLID_CACHE_MAGIC, &SolidCacheHeader { low: shape.low.to_array(), high: shape.high.to_array() })
}

fn valid_bvh(nodes: &[Node], tri_count: usize) -> bool {
    if nodes.is_empty() {
        return tri_count == 0;
    }
    let mut depth = vec![0u8; nodes.len()];
    for i in (0..nodes.len()).rev() {
        let node = &nodes[i];
        if node.count == 0 {
            let left = node.first as usize;
            let Some(right) = left.checked_add(1) else {
                return false;
            };
            if left <= i || right >= nodes.len() {
                return false;
            }
            let d = depth[left].max(depth[right]).saturating_add(1);
            if d >= 64 {
                return false;
            }
            depth[i] = d;
        } else {
            let Some(end) = (node.first as usize).checked_add(node.count as usize) else {
                return false;
            };
            if end > tri_count {
                return false;
            }
            depth[i] = 1;
        }
    }
    true
}

fn load_solid_cache(path: &Path) -> Option<Shape> {
    let blobs = heaven_asset::blob::Blobs::open_cache(path).ok()?;
    if blobs.kind() != SOLID_CACHE_MAGIC {
        return None;
    }
    let header: SolidCacheHeader = blobs.header().ok()?;
    let nodes = blobs.get::<Node>("nodes").ok()?;
    let tris = blobs.get::<Triangle>("triangles").ok()?;
    if !valid_bvh(nodes, tris.len()) {
        return None;
    }
    Some(Shape { data: ShapeData::Mapped(Arc::new(blobs)), low: Vec3::from_array(header.low), high: Vec3::from_array(header.high) })
}

impl Slot {
    fn get(&self, name: &str, fetch: &Fetch, origin: Option<&Origin>) -> &Shape {
        self.shape.get_or_init(|| {
            let _s = heaven_asset::trace::span_detail("solid", "solid.slot_get", || name.to_owned());
            // Revalidate the mesh's resolved path and stamp before touching the disk cache so a
            // checkout-local override or concurrent update cannot read or poison a shared cache key.
            let valid_before = self.source.is_some() && origin.and_then(|o| o(name)) == self.source;
            let cache_path = self.source.as_ref().filter(|_| valid_before && crate::derived_cache_enabled()).map(solid_cache_path);
            if let Some(path) = &cache_path
                && let Some(cached) = load_solid_cache(path)
            {
                let _sh = heaven_asset::trace::span("solid", "solid.cache_hit");
                heaven_asset::disk_cache::touch(path);
                return cached;
            }
            let read = fetch(name);
            let still_same = valid_before && origin.and_then(|o| o(name)) == self.source;
            if read.is_none() || (origin.is_some() && !still_same) {
                self.tainted.store(true, Ordering::Release);
            }
            if let Some(source) = &self.source
                && (read.is_none() || !still_same)
            {
                // It may work the next time, or its origin/stamp changed (e.g. a local override appeared).
                slots(|it| it.all.remove(source));
            }
            let shape = {
                let _sb = heaven_asset::trace::span("solid", "solid.shape_new");
                Shape::new(read.unwrap_or_default())
            };
            if still_same
                && let Some(path) = &cache_path
                && shape.triangles().len() >= SOLID_CACHE_MIN_TRIS
                && save_solid_cache(path, &shape).is_ok()
            {
                crate::prune_derived_cache();
            }
            shape
        })
    }
}

struct Mesh {
    name: String,
    slot: Arc<Slot>,
}

/// One mesh where it stands.
#[derive(Clone, Copy, Debug)]
struct Piece {
    mesh: u32,
    place: Affine3A,
    back: Affine3A,
    local_low: Vec3,
    local_high: Vec3,
    low: Vec3,
    high: Vec3,
    /// It stops nobody for now, such as a pane that broke.
    away: bool,
    /// Nobody sees it. It keeps people out of the water, and lets things through.
    unseen: bool,
    /// It was put down as one that moves, whether it ever did or not.
    moves: bool,
    /// It stands on the list of loose ones, and what a tree says of it is no longer so.
    loose: bool,
}

/// How wide somebody is at which height above the ground: from, until and radius. Narrower at both ends, so that he comes over
/// a stair and under a vault.
pub type Body = [(f32, f32, f32); 3];

/// What a look or a step met.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The part of the way that was free.
    pub share: f32,
    pub piece: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Floor {
    pub high: f32,
    pub piece: usize,
}

/// Everything solid in a place.
pub struct Solids {
    meshes: Vec<Mesh>,
    pieces: Vec<Piece>,
    /// What never moves.
    tree: Tree,
    /// What may move. A wood has thousands of those, and hardly any ever does.
    resting: Tree,
    /// Pieces that moved or came since the trees were made. Everybody looks at each of them.
    loose: Vec<usize>,
    is_ready: bool,
    /// No two places have the same, also when one was read again.
    pub id: u32,
    /// Goes up when something is there no more, or again.
    pub changed: u32,
    fetch: Fetch,
    origin: Option<Origin>,
}

fn spread(low: Vec3, high: Vec3, place: &Affine3A) -> (Vec3, Vec3) {
    let (middle, half) = (place.transform_point3((low + high) / 2.0), (high - low) / 2.0);
    let by = Vec3::from(place.x_axis.abs() * half.x + place.y_axis.abs() * half.y + place.z_axis.abs() * half.z);
    (middle - by, middle + by)
}

impl Solids {
    /// Its shapes are its own. Two places can have another mesh under the same name, such as the boxes that somebody generates.
    pub fn new(fetch: Fetch) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            meshes: Vec::new(),
            pieces: Vec::new(),
            tree: Tree::default(),
            resting: Tree::default(),
            loose: Vec::new(),
            is_ready: false,
            changed: 0,
            fetch,
            origin: None,
        }
    }

    /// Has the shapes that `origin` knows in common with every other place that is open.
    pub(crate) fn common(fetch: Fetch, origin: Origin) -> Self {
        Self { origin: Some(origin), ..Self::new(fetch) }
    }

    /// Puts a mesh somewhere. `bounds` is how large it is on its own axes, and `moves` is for something that will not stay there.
    pub fn stand(&mut self, mesh: &str, place: Affine3A, bounds: (Vec3, Vec3), moves: bool) -> usize {
        let known = self.meshes.iter().position(|it| it.name == mesh).unwrap_or_else(|| {
            let source = self.origin.as_ref().and_then(|it| it(mesh));
            self.meshes.push(Mesh { name: mesh.into(), slot: source.map_or_else(Arc::default, |it| slots(|all| all.of(it))) });
            self.meshes.len() - 1
        });
        let (low, high) = spread(bounds.0, bounds.1, &place);
        let loose = moves || self.is_ready;
        self.pieces.push(Piece {
            mesh: known as u32,
            place,
            back: place.inverse(),
            local_low: bounds.0,
            local_high: bounds.1,
            low,
            high,
            away: false,
            unseen: false,
            moves,
            loose,
        });
        if loose {
            self.loose.push(self.pieces.len() - 1);
        }
        self.pieces.len() - 1
    }

    /// Call this once after everything stands. What comes or moves later is found as well, only not as fast.
    pub fn ready(&mut self) {
        self.loose.clear();
        self.pieces.iter_mut().for_each(|it| it.loose = false);
        [self.tree, self.resting] = [false, true].map(|moves| {
            let own: Vec<usize> = (0..self.pieces.len()).filter(|index| self.pieces[*index].moves == moves).collect();
            let mut tree = Tree::new(&own.iter().map(|index| self.bounds(*index)).collect::<Vec<_>>());
            tree.order.iter_mut().for_each(|it| *it = own[*it as usize] as u32);
            tree
        });
        self.is_ready = true;
    }

    /// Takes the shapes over that somebody already read for the place as it was. `changed` says which meshes are others now.
    pub fn share(&mut self, before: &Self, changed: impl Fn(&str) -> bool) {
        let known: HashMap<&str, &Arc<Slot>> = before.meshes.iter().map(|it| (it.name.as_str(), &it.slot)).collect();
        for mesh in &mut self.meshes {
            if let Some(before) = known.get(mesh.name.as_str()).filter(|it| it.shape.get().is_some() && !changed(&mesh.name)) {
                mesh.slot = (*before).clone();
            }
        }
    }

    /// Moves a piece. Say it when putting the piece down, because others ask what may move.
    pub fn shift(&mut self, piece: usize, place: Affine3A) {
        let shape = self.shape(piece);
        let (low, high) = spread(shape.low, shape.high, &place);
        let it = &mut self.pieces[piece];
        (it.place, it.back, it.low, it.high) = (place, place.inverse(), low, high);
        if self.is_ready && !it.loose {
            it.loose = true;
            self.loose.push(piece);
        }
    }

    /// This piece only keeps people out, and a thing flies through it.
    pub fn unsee(&mut self, piece: usize) {
        self.pieces[piece].unseen = true;
    }

    pub fn is_unseen(&self, piece: usize) -> bool {
        self.pieces[piece].unseen
    }

    /// Lets somebody walk and look through it, or not any more.
    pub fn hide(&mut self, piece: usize, away: bool) {
        self.changed += u32::from(self.pieces[piece].away != away);
        self.pieces[piece].away = away;
    }

    pub fn is_away(&self, piece: usize) -> bool {
        self.pieces[piece].away
    }

    pub fn place(&self, piece: usize) -> Affine3A {
        self.pieces[piece].place
    }

    pub fn name(&self, piece: usize) -> &str {
        &self.meshes[self.pieces[piece].mesh as usize].name
    }

    /// Content fingerprint of all solid meshes, their raw file stamps, and piece placements.
    pub(crate) fn fingerprint(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        self.meshes.len().hash(&mut h);
        for mesh in &self.meshes {
            mesh.name.hash(&mut h);
            if let Some((path, stamp)) = &mesh.slot.source {
                path.hash(&mut h);
                stamp.hash(&mut h);
            }
        }
        self.pieces.len().hash(&mut h);
        for piece in &self.pieces {
            piece.mesh.hash(&mut h);
            for f in piece.place.to_cols_array() {
                f.to_bits().hash(&mut h);
            }
            for f in [
                piece.local_low.x,
                piece.local_low.y,
                piece.local_low.z,
                piece.local_high.x,
                piece.local_high.y,
                piece.local_high.z,
                piece.low.x,
                piece.low.y,
                piece.low.z,
                piece.high.x,
                piece.high.y,
                piece.high.z,
            ] {
                f.to_bits().hash(&mut h);
            }
            piece.away.hash(&mut h);
            piece.unseen.hash(&mut h);
            piece.moves.hash(&mut h);
        }
        h.finish()
    }

    /// Whether every registered mesh slot loaded cleanly and still resolves to its registered origin/stamp.
    pub(crate) fn cache_stable(&self) -> bool {
        self.meshes.iter().all(|mesh| {
            !mesh.slot.tainted.load(Ordering::Acquire) && (self.origin.is_none() || self.origin.as_ref().and_then(|o| o(&mesh.name)) == mesh.slot.source)
        })
    }

    pub fn len(&self) -> usize {
        self.pieces.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pieces.is_empty()
    }

    /// How large a piece is where it stands.
    pub fn bounds(&self, piece: usize) -> (Vec3, Vec3) {
        (self.pieces[piece].low, self.pieces[piece].high)
    }

    fn shape(&self, piece: usize) -> &Shape {
        let mesh = &self.meshes[self.pieces[piece].mesh as usize];
        mesh.slot.get(&mesh.name, &self.fetch, self.origin.as_ref())
    }

    /// Reads everything this near on all cores, before somebody bumps into it.
    pub fn fetch(&self, at: Vec3, reach: f32) {
        let mut near = Vec::new();
        self.near(at - Vec3::splat(reach), at + Vec3::splat(reach), &|_| false, |piece| {
            if !self.is_here(piece) {
                near.push(piece);
            }
        });
        near.into_par_iter().for_each(|piece| {
            self.shape(piece);
        });
    }

    /// The same beside the game, the nearest first, for what somebody may come near later.
    pub fn fetch_ahead(&self, at: Vec3, reach: f32) {
        let mut near: Vec<(f32, String, Arc<Slot>)> = Vec::new();
        self.near(at - Vec3::splat(reach), at + Vec3::splat(reach), &|_| false, |piece| {
            let it = &self.pieces[piece];
            let mesh = &self.meshes[it.mesh as usize];
            if !self.is_here(piece) && !near.iter().any(|other| Arc::ptr_eq(&other.2, &mesh.slot)) {
                near.push((at.clamp(it.low, it.high).distance(at), mesh.name.clone(), mesh.slot.clone()));
            }
        });
        if near.is_empty() {
            return;
        }
        near.sort_by(|a, b| a.0.total_cmp(&b.0));
        let fetch = self.fetch.clone();
        let origin = self.origin.clone();
        std::thread::spawn(move || {
            near.into_iter().for_each(|(_, name, slot)| {
                slot.get(&name, &fetch, origin.as_ref());
            })
        });
    }

    /// Whether the triangles of a piece are here already. Whoever only listens does not wait for them.
    pub fn is_here(&self, piece: usize) -> bool {
        self.meshes[self.pieces[piece].mesh as usize].slot.shape.get().is_some()
    }

    fn near(&self, low: Vec3, high: Vec3, skip: &dyn Fn(usize) -> bool, mut each: impl FnMut(usize)) {
        let mut look = |index: usize| {
            let it = &self.pieces[index];
            if !it.away && !it.low.cmpgt(high).any() && !it.high.cmplt(low).any() && !skip(index) {
                each(index);
            }
        };
        for tree in [&self.tree, &self.resting] {
            tree.near(low, high, |index| {
                if !self.pieces[index].loose {
                    look(index);
                }
            });
        }
        self.loose.iter().for_each(|index| look(*index));
    }

    /// Every triangle near a box, where it stands.
    fn triangles(&self, low: Vec3, high: Vec3, skip: &dyn Fn(usize) -> bool, mut each: impl FnMut(usize, Triangle)) {
        self.near(low, high, skip, |index| {
            let (shape, piece) = (self.shape(index), &self.pieces[index]);
            let (inner, outer) = spread(low, high, &piece.back);
            let tris = shape.triangles();
            shape.near(inner, outer, |it| {
                let triangle = tris[it].map(|at| piece.place.transform_point3(at));
                let least = triangle[0].min(triangle[1]).min(triangle[2]);
                let most = triangle[0].max(triangle[1]).max(triangle[2]);
                if !least.cmpgt(high).any() && !most.cmplt(low).any() {
                    each(index, triangle);
                }
            });
        });
    }

    /// Every triangle near a box, of every piece that is not skipped.
    pub fn triangles_in(&self, low: Vec3, high: Vec3, skip: &dyn Fn(usize) -> bool, each: impl FnMut(usize, Triangle)) {
        self.triangles(low, high, skip, each);
    }

    /// Every triangle near a box, of what never moves.
    pub fn still(&self, low: Vec3, high: Vec3, mut each: impl FnMut(Triangle)) {
        self.near(low, high, &|index| self.pieces[index].moves || self.pieces[index].unseen, |index| {
            self.of(index, &self.pieces[index].place, low, high, &mut each);
        });
    }

    /// The pieces that may move and are near a box now.
    pub fn moving(&self, low: Vec3, high: Vec3) -> impl Iterator<Item = usize> + '_ {
        let mut found = Vec::new();
        self.near(low, high, &|index| !self.pieces[index].moves, |index| found.push(index));
        found.sort_unstable();
        found.into_iter()
    }

    /// The corners of a mesh on its own axes, also of one that stands nowhere.
    pub fn points(&self, mesh: &str) -> Vec<Vec3> {
        (self.fetch)(mesh).unwrap_or_default().into_iter().flatten().collect()
    }

    pub fn moves(&self, piece: usize) -> bool {
        self.pieces[piece].moves
    }

    /// Every triangle of one piece near a box. Both are on its own axes, in metres of the world.
    pub fn own(&self, piece: usize, low: Vec3, high: Vec3, mut each: impl FnMut(Triangle)) {
        let (scale, ..) = self.pieces[piece].place.to_scale_rotation_translation();
        self.of(piece, &Affine3A::from_scale(scale), low, high, &mut each);
    }

    fn of(&self, piece: usize, place: &Affine3A, low: Vec3, high: Vec3, each: &mut impl FnMut(Triangle)) {
        let shape = self.shape(piece);
        let (inner, outer) = spread(low, high, &place.inverse());
        let tris = shape.triangles();
        shape.near(inner, outer, |it| {
            let triangle = tris[it].map(|at| place.transform_point3(at));
            let least = triangle[0].min(triangle[1]).min(triangle[2]);
            let most = triangle[0].max(triangle[1]).max(triangle[2]);
            if !least.cmpgt(high).any() && !most.cmplt(low).any() {
                each(triangle);
            }
        });
    }

    /// The first thing on a straight way.
    pub fn ray(&self, from: Vec3, to: Vec3, skip: &dyn Fn(usize) -> bool) -> Option<Hit> {
        let mut best = Hit { share: 1.0, piece: usize::MAX };
        // The box around the whole way. Pieces share a box in the tree, and one across the city would be read for nothing.
        let (low, high) = (from.min(to), from.max(to));
        let mut look = |index: usize, most: &mut f32| {
            let piece = &self.pieces[index];
            if piece.away || piece.low.cmpgt(high).any() || piece.high.cmplt(low).any() || skip(index) {
                return;
            }
            let shape = self.shape(index);
            let (own, way) = (piece.back.transform_point3(from), piece.back.transform_vector3(to - from));
            let before = *most;
            let tris = shape.triangles();
            shape.along(own, way, most, |it, most| {
                if let Some(share) = meets(own, way, &tris[it]).filter(|it| *it < *most) {
                    *most = share;
                }
            });
            if *most < before {
                best = Hit { share: *most, piece: index };
            }
        };
        let mut most = 1.0;
        for tree in [&self.tree, &self.resting] {
            tree.along(from, to - from, &mut most, |index, most| {
                if !self.pieces[index].loose {
                    look(index, most);
                }
            });
        }
        for index in &self.loose {
            look(*index, &mut most);
        }
        (best.piece != usize::MAX).then_some(best)
    }

    /// Whether nothing stands between two points.
    pub fn clear(&self, from: Vec3, to: Vec3, skip: &dyn Fn(usize) -> bool) -> bool {
        self.ray(from, to, skip).is_none()
    }

    /// The highest ground within `radius` of a point, from `up` above it to `down` below it.
    pub fn floor(&self, at: Vec3, up: f32, down: f32, radius: f32) -> Option<Floor> {
        let (low, high) = (at - vec3(radius, radius, down), at + vec3(radius, radius, up));
        let mut best: Option<Floor> = None;
        self.triangles(low, high, &|_| false, |piece, triangle| {
            let normal = (triangle[1] - triangle[0]).cross(triangle[2] - triangle[0]);
            if normal.z.abs() < FLOOR * normal.length() || normal.z == 0.0 {
                return;
            }
            let flat = triangle.map(Vec3::xy);
            let nearest = nearest(&flat, at.xy());
            if nearest.distance_squared(at.xy()) > radius * radius + 1e-8 {
                return;
            }
            let high = triangle[0].z - ((nearest - flat[0]).dot(normal.xy())) / normal.z;
            if high <= at.z + up && high >= at.z - down && best.is_none_or(|it| high > it.high) {
                best = Some(Floor { high, piece });
            }
        });
        best
    }

    /// How far somebody who stands at `feet` has to go aside, away from the wall he is deepest in. None when he stands free.
    pub fn push(&self, feet: Vec3, body: &Body, skip: &dyn Fn(usize) -> bool) -> Option<Vec2> {
        self.against(feet, body, skip).map(|it| it.1)
    }

    /// The same with the piece that he stands in the deepest.
    pub fn against(&self, feet: Vec3, body: &Body, skip: &dyn Fn(usize) -> bool) -> Option<(usize, Vec2)> {
        let widest = body.iter().map(|it| it.2).fold(0.0, f32::max);
        let (low, high) = (feet + vec3(-widest, -widest, body[0].0), feet + vec3(widest, widest, body[2].1));
        let mut worst: Option<(f32, usize, Vec2)> = None;
        self.triangles(low, high, skip, |piece, triangle| {
            let normal = (triangle[1] - triangle[0]).cross(triangle[2] - triangle[0]);
            let long = normal.length();
            let slope = if long > 0.0 && normal.z.abs() > FLOOR * long { normal.xy().length() / normal.z.abs() } else { 0.0 };
            for (from, until, radius) in body {
                // A slope he can walk up is no wall, although it rises in front of his feet.
                let (from, until) = (feet.z + from + slope * radius, feet.z + until);
                let mut corners = [Vec2::ZERO; 8];
                let count = cut(&triangle, from, until, &mut corners);
                if count == 0 {
                    continue;
                }
                let nearest = nearest(&corners[..count], feet.xy());
                let away = feet.xy() - nearest;
                let far = away.length();
                let deep = radius - far;
                if deep > 0.0 && worst.is_none_or(|(most, ..)| deep > most) {
                    let way = if far > 1e-4 { away / far } else { normal.xy().normalize_or(vec2(0.0, 1.0)) };
                    worst = Some((deep, piece, way * deep));
                }
            }
        });
        worst.map(|(_, piece, way)| (piece, way))
    }
}

/// Where a way from `from` meets a triangle, as a share of the way.
fn meets(from: Vec3, way: Vec3, [a, b, c]: &Triangle) -> Option<f32> {
    let (one, two) = (*b - *a, *c - *a);
    let across = way.cross(two);
    let flat = one.dot(across);
    if flat.abs() < 1e-12 {
        return None;
    }
    let to = from - *a;
    let u = to.dot(across) / flat;
    let turned = to.cross(one);
    let v = way.dot(turned) / flat;
    let share = two.dot(turned) / flat;
    (u >= -1e-6 && v >= -1e-6 && u + v <= 1.0 + 1e-6 && share > 0.0).then_some(share)
}

/// The nearest point of a flat shape without dents, or the point itself inside it.
fn nearest(corners: &[Vec2], at: Vec2) -> Vec2 {
    let (mut best, mut least) = (corners[0], f32::INFINITY);
    let (mut left, mut right) = (false, false);
    for (index, a) in corners.iter().enumerate() {
        let side = corners[(index + 1) % corners.len()] - *a;
        let turn = side.perp_dot(at - *a);
        left |= turn > 0.0;
        right |= turn < 0.0;
        let share = if side.length_squared() > 0.0 { ((at - *a).dot(side) / side.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        let there = *a + side * share;
        let far = there.distance_squared(at);
        if far < least {
            (best, least) = (there, far);
        }
    }
    if left != right && corners.len() > 2 { at } else { best }
}

/// The part of a triangle between two heights, seen from above. Returns its number of corners.
fn cut(triangle: &Triangle, low: f32, high: f32, out: &mut [Vec2; 8]) -> usize {
    let mut from = [Vec3::ZERO; 8];
    from[..3].copy_from_slice(triangle);
    let mut count = 3;
    for (edge, sign) in [(low, 1.0), (high, -1.0)] {
        let mut kept = [Vec3::ZERO; 8];
        let mut many = 0;
        for index in 0..count {
            let (a, b) = (from[index], from[(index + 1) % count]);
            let (over, under) = (sign * (a.z - edge), sign * (b.z - edge));
            if over >= 0.0 {
                kept[many] = a;
                many += 1;
            }
            if (over >= 0.0) != (under >= 0.0) {
                kept[many] = a.lerp(b, over / (over - under));
                many += 1;
            }
        }
        (from, count) = (kept, many);
        if count == 0 {
            return 0;
        }
    }
    for (to, from) in out.iter_mut().zip(&from[..count]) {
        *to = from.xy();
    }
    count
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;

    /// A floor of ten metres with a wall two metres to the north, that is turned a little.
    fn room() -> Solids {
        let fetch: Fetch = Arc::new(|name| {
            Some(if name == "floor" { Shape::block(vec3(0.0, 0.0, -0.1), vec3(10.0, 10.0, 0.2)) } else { Shape::block(Vec3::Z, vec3(4.0, 0.2, 2.0)) })
        });
        let mut made = Solids::new(fetch);
        made.stand("floor", Affine3A::IDENTITY, (vec3(-5.0, -5.0, -0.2), vec3(5.0, 5.0, 0.0)), false);
        made.stand(
            "wall",
            Affine3A::from_rotation_translation(Quat::from_rotation_z(0.3), vec3(0.0, 2.0, 0.0)),
            (vec3(-2.0, -0.1, 0.0), vec3(2.0, 0.1, 2.0)),
            false,
        );
        made.stand("wall", Affine3A::from_translation(vec3(4.0, 0.0, 0.0)), (vec3(-2.0, -0.1, 0.0), vec3(2.0, 0.1, 2.0)), true);
        made.ready();
        made
    }

    #[test]
    fn a_look_ends_at_the_wall_and_not_behind_it() {
        let room = room();
        let hit = room.ray(Vec3::Z, vec3(0.0, 4.0, 1.0), &|_| false).unwrap();
        assert!((hit.share * 4.0 - (2.0 - 0.1 / 0.3_f32.cos())).abs() < 1e-3 && hit.piece == 1, "{hit:?}");
        assert!(room.clear(Vec3::Z, vec3(0.0, 4.0, 1.0), &|piece| piece == 1));
        assert!(room.clear(Vec3::Z, vec3(0.0, 1.0, 1.0), &|_| false) && room.clear(vec3(0.0, 0.0, 2.5), vec3(0.0, 4.0, 2.5), &|_| false));
    }

    #[test]
    fn a_body_is_pushed_out_of_a_wall_and_walks_on_a_floor() {
        let room = room();
        let body: Body = [(0.28, 0.6, 0.22), (0.6, 1.25, 0.32), (1.25, 1.52, 0.22)];
        let feet = vec3(0.0, 1.75, 0.0);
        let way = room.push(feet, &body, &|_| false).unwrap();
        assert!(room.push(feet + (way * 1.001).extend(0.0), &body, &|_| false).is_none(), "{way}");
        assert!(way.y < 0.0 && room.push(Vec3::ZERO, &body, &|_| false).is_none());
        assert_eq!(room.floor(vec3(0.0, 0.0, 0.1), 0.3, 0.3, 0.1).unwrap(), Floor { high: 0.0, piece: 0 });
        assert!(room.floor(vec3(-5.2, 0.0, 0.0), 0.3, 0.3, 0.1).is_none() && room.floor(vec3(-5.05, 0.0, 0.0), 0.3, 0.3, 0.1).is_some());
    }

    #[test]
    fn what_moves_is_solid_where_it_is_now() {
        let mut room = room();
        let (from, to) = (vec3(4.0, -1.0, 1.0), vec3(4.0, 1.0, 1.0));
        assert!(!room.clear(from, to, &|_| false));
        room.shift(2, Affine3A::from_translation(vec3(4.0, 3.0, 0.0)));
        assert!(room.clear(from, to, &|_| false) && !room.clear(from, vec3(4.0, 4.0, 1.0), &|_| false));
        room.hide(2, true);
        assert!(room.clear(from, vec3(4.0, 4.0, 1.0), &|_| false));
    }

    #[test]
    fn a_slope_is_a_floor_and_a_steep_one_a_wall() {
        for (degrees, walks) in [(30.0_f32, true), (60.0, false)] {
            let fetch: Fetch = Arc::new(|_| Some(Shape::block(vec3(0.0, 0.0, -0.1), vec3(8.0, 8.0, 0.2))));
            let mut made = Solids::new(fetch);
            made.stand("ramp", Affine3A::from_rotation_x(degrees.to_radians()), (vec3(-4.0, -4.0, -0.2), vec3(4.0, 4.0, 0.0)), false);
            made.ready();
            let body: Body = [(0.28, 0.6, 0.22), (0.6, 1.25, 0.32), (1.25, 1.52, 0.22)];
            assert_eq!(made.floor(Vec3::ZERO, 0.28, 0.28, 0.0).is_some(), walks);
            assert_eq!(made.push(Vec3::ZERO, &body, &|_| false).is_none(), walks, "{degrees}");
        }
    }

    /// The same numbers every time, from 0 to 1.
    fn numbers(seed: u32) -> impl FnMut() -> f32 {
        let mut state = seed;
        move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (state >> 8) as f32 / (1u32 << 24) as f32
        }
    }

    /// The first thing on a way when somebody tries every triangle of everything that is there.
    fn by_hand(made: &Solids, from: Vec3, to: Vec3, skip: &dyn Fn(usize) -> bool) -> f32 {
        let there = (0..made.len()).filter(|it| !made.is_away(*it) && !skip(*it));
        let all = there.flat_map(|it| made.shape(it).triangles().iter().map(move |corners| corners.map(|at| made.place(it).transform_point3(at))));
        all.filter_map(|it| meets(from, to - from, &it)).fold(1.0, f32::min)
    }

    #[test]
    fn every_question_has_the_answer_of_somebody_who_tries_everything() {
        let mut dice = numbers(7);
        let half = vec3(0.6, 0.3, 1.0);
        let mut made = Solids::new(Arc::new(move |_: &str| Some(Shape::block(Vec3::ZERO, half * 2.0))));
        let mut somewhere = || {
            let turn = Quat::from_rotation_z(dice() * 6.0) * Quat::from_rotation_x(dice());
            Affine3A::from_rotation_translation(turn, vec3(dice(), dice(), dice() * 0.2) * 40.0)
        };
        let stand = |made: &mut Solids, count: usize, place: &mut dyn FnMut() -> Affine3A| {
            for index in 0..count {
                made.stand("post", place(), (-half, half), index % 4 > 0);
            }
        };
        stand(&mut made, 400, &mut somewhere);
        // Some stand elsewhere before the trees are there, as an open door does.
        (0..20).for_each(|it| made.shift(it * 3, somewhere()));
        let mut roll = numbers(99);
        let mut check = |made: &Solids, loose: usize, when: &str| {
            assert_eq!(made.loose.len(), loose, "{when}");
            let mut hits = 0;
            for _ in 0..300 {
                let [from, to] = [(); 2].map(|()| vec3(roll(), roll(), roll() * 0.2) * 40.0);
                for skip in [&(|_| false) as &dyn Fn(usize) -> bool, &|it| it % 5 == 0] {
                    let (found, wants) = (made.ray(from, to, skip), by_hand(made, from, to, skip));
                    let share = found.map_or(1.0, |it| it.share);
                    assert!((share - wants).abs() < 1e-3, "{when}: {found:?} and not {wants}");
                    assert!(found.is_none_or(|it| !made.is_away(it.piece) && !skip(it.piece)), "{when}");
                    hits += usize::from(found.is_some());
                }
                let (low, high) = (from.min(from + (to - from) * 0.2), from.max(from + (to - from) * 0.2));
                let touches = |it: &usize| {
                    let (a, b) = made.bounds(*it);
                    !made.is_away(*it) && a.cmple(high).all() && b.cmpge(low).all()
                };
                let mut near = Vec::new();
                made.near(low, high, &|_| false, |it| near.push(it));
                near.sort_unstable();
                assert_eq!(near, (0..made.len()).filter(touches).collect::<Vec<_>>(), "{when}: each of them, and only once");
                let moving: Vec<_> = made.moving(low, high).collect();
                assert_eq!(moving, near.iter().copied().filter(|it| made.moves(*it)).collect::<Vec<_>>(), "{when}");
                let (mut still, mut wants) = (0, 0);
                made.still(low, high, |_| still += 1);
                near.iter().filter(|it| !made.moves(**it)).for_each(|it| made.of(*it, &made.place(*it), low, high, &mut |_| wants += 1));
                assert_eq!(still, wants, "{when}");
            }
            assert!(hits > 100, "{when}: only {hits} of them met something");
        };
        made.ready();
        check(&made, 0, "at rest");
        // Each of them twice, and still once on the list.
        (0..40).chain(0..40).for_each(|it| made.shift(it * 7, somewhere()));
        check(&made, 40, "shifted");
        (0..90).for_each(|it| made.hide(it * 3, true));
        check(&made, 40, "hidden");
        (0..30).for_each(|it| made.hide(it * 6, false));
        stand(&mut made, 60, &mut somewhere);
        (0..10).for_each(|it| made.shift(400 + it, somewhere()));
        check(&made, 100, "with late ones");
        assert!((0..made.len()).all(|it| made.moves(it) == (it % 4 > 0)), "a shift changes nothing about what may move");
        made.ready();
        check(&made, 0, "at rest again");
    }

    /// Counts how often a mesh is read, and takes a while over it.
    fn counting(count: &Arc<AtomicU32>, works: bool) -> Fetch {
        let count = count.clone();
        Arc::new(move |_| {
            count.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(20));
            works.then(|| Shape::block(Vec3::ZERO, Vec3::ONE))
        })
    }

    fn common(count: &Arc<AtomicU32>, works: bool, file: &str, stamp: &str) -> Solids {
        let source = (PathBuf::from(file), stamp.to_owned());
        let mut made = Solids::common(counting(count, works), Arc::new(move |name| (name != "own").then(|| source.clone())));
        made.stand("post", Affine3A::IDENTITY, (Vec3::splat(-0.5), Vec3::splat(0.5)), false);
        made.ready();
        made
    }

    #[test]
    fn places_that_are_open_together_read_a_mesh_once() {
        let count = Arc::new(AtomicU32::new(0));
        let all: Vec<Solids> = (0..8).map(|_| common(&count, true, "once", "1")).collect();
        let start = std::sync::Barrier::new(all.len());
        std::thread::scope(|scope| {
            for it in &all {
                scope.spawn(|| {
                    start.wait();
                    assert!(!it.clear(Vec3::X * 2.0, Vec3::X * -2.0, &|_| false));
                });
            }
        });
        assert_eq!(count.load(Ordering::Relaxed), 1);
        // The file is another one now, and whoever is there already keeps what he has.
        let edited = common(&count, true, "once", "2");
        assert!(!edited.is_here(0) && all[0].is_here(0));
        edited.fetch(Vec3::ZERO, 1.0);
        assert_eq!(count.load(Ordering::Relaxed), 2);
        assert!(!Arc::ptr_eq(&edited.meshes[0].slot, &all[0].meshes[0].slot));
    }

    #[test]
    fn a_shape_leaves_with_the_last_place_that_has_it() {
        let count = Arc::new(AtomicU32::new(0));
        let first = common(&count, true, "leaves", "1");
        first.fetch(Vec3::ZERO, 1.0);
        let slot = Arc::downgrade(&first.meshes[0].slot);
        let next = common(&count, true, "leaves", "1");
        drop(first);
        assert!(next.is_here(0) && count.load(Ordering::Relaxed) == 1);
        drop(next);
        assert!(slot.upgrade().is_none());
        // The names of what is gone do not add up either.
        let mut slots = Slots::default();
        for index in 0..5000 {
            slots.of((PathBuf::from("many"), index.to_string()));
            assert!(slots.all.len() <= 256);
        }
    }

    #[test]
    fn what_could_not_be_read_or_has_no_source_is_nobody_elses() {
        let count = Arc::new(AtomicU32::new(0));
        let broken = common(&count, false, "broken", "1");
        broken.fetch(Vec3::ZERO, 1.0);
        let next = common(&count, true, "broken", "1");
        assert!(broken.is_here(0) && !next.is_here(0));
        next.fetch(Vec3::ZERO, 1.0);
        assert!(!next.clear(Vec3::X * 2.0, Vec3::X * -2.0, &|_| false));
        let [one, two] = [(); 2].map(|()| {
            let mut made = common(&count, true, "own", "1");
            let own = made.stand("own", Affine3A::IDENTITY, (Vec3::splat(-0.5), Vec3::splat(0.5)), true);
            made.meshes[made.pieces[own].mesh as usize].slot.clone()
        });
        assert!(!Arc::ptr_eq(&one, &two));
    }

    #[test]
    fn parallel_tree_and_solid_cache_roundtrip_match_raycasts() {
        // Grid large enough (>16384 tris) to exercise parallel BVH build and disk cache roundtrip.
        let mut tris = Vec::with_capacity(20_000);
        for y in 0..100 {
            for x in 0..100 {
                let (x0, y0) = (x as f32 * 0.1, y as f32 * 0.1);
                let (x1, y1) = (x0 + 0.1, y0 + 0.1);
                let z = (x0 * 0.5).sin() * 0.2 + (y0 * 0.3).cos() * 0.2;
                tris.push([vec3(x0, y0, z), vec3(x1, y0, z), vec3(x1, y1, z)]);
                tris.push([vec3(x0, y0, z), vec3(x1, y1, z), vec3(x0, y1, z)]);
            }
        }
        let shape = Shape::new(tris);
        let path = std::env::temp_dir().join(format!("heaven-solid-cache-{}.heav", std::process::id()));
        save_solid_cache(&path, &shape).unwrap();
        let loaded = load_solid_cache(&path).unwrap();
        assert_eq!(loaded.nodes().len(), shape.nodes().len());
        assert_eq!(loaded.triangles().len(), shape.triangles().len());
        assert_eq!((loaded.low, loaded.high), (shape.low, shape.high));
        for (x, y) in [(1.23f32, 4.56f32), (8.88, 2.11), (0.05, 9.95)] {
            let from = vec3(x, y, 2.0);
            let to = vec3(x, y, -2.0);
            let mut m1 = 1.0f32;
            let mut m2 = 1.0f32;
            let way = to - from;
            let t1 = shape.triangles();
            shape.along(from, way, &mut m1, |i, most| {
                if let Some(hit) = meets(from, way, &t1[i])
                    && hit < *most
                {
                    *most = hit;
                }
            });
            let t2 = loaded.triangles();
            loaded.along(from, way, &mut m2, |i, most| {
                if let Some(hit) = meets(from, way, &t2[i])
                    && hit < *most
                {
                    *most = hit;
                }
            });
            assert!(m1 < 1.0 && (m1 - m2).abs() < 1e-6, "{m1} vs {m2}");
        }
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn fingerprint_changes_when_generated_box_dimensions_change() {
        let fetch: Fetch = Arc::new(|_| None);
        let rot = Affine3A::from_rotation_z(std::f32::consts::FRAC_PI_4);
        let mut a = Solids::new(Arc::clone(&fetch));
        a.stand("box#0", rot, (vec3(-1.0, -0.5, -0.5), vec3(1.0, 0.5, 0.5)), false);
        let mut b = Solids::new(fetch);
        b.stand("box#0", rot, (vec3(-0.5, -1.0, -0.5), vec3(0.5, 1.0, 0.5)), false);
        assert_ne!(a.fingerprint(), b.fingerprint());
    }

    #[test]
    fn parallel_rayon_workers_contending_on_same_large_mesh_never_deadlock() {
        use rayon::prelude::*;

        let mut tris = Vec::with_capacity(20_000);
        for y in 0..100 {
            for x in 0..100 {
                let (x0, y0) = (x as f32 * 0.1, y as f32 * 0.1);
                let (x1, y1) = (x0 + 0.1, y0 + 0.1);
                tris.push([vec3(x0, y0, 0.0), vec3(x1, y0, 0.0), vec3(x1, y1, 0.0)]);
                tris.push([vec3(x0, y0, 0.0), vec3(x1, y1, 0.0), vec3(x0, y1, 0.0)]);
            }
        }
        let fetch: Fetch = Arc::new(move |_| Some(tris.clone()));
        let mut solids = Solids::new(fetch);
        solids.stand("grid", Affine3A::IDENTITY, (vec3(0.0, 0.0, -1.0), vec3(10.0, 10.0, 1.0)), false);
        solids.ready();

        let outer = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let hits: usize = outer.install(|| {
            (0..64)
                .into_par_iter()
                .filter(|&i| {
                    let x = (i % 8) as f32 + 0.5;
                    let y = (i / 8) as f32 + 0.5;
                    solids.ray(vec3(x, y, 2.0), vec3(x, y, -2.0), &|_| false).is_some()
                })
                .count()
        });
        assert_eq!(hits, 64);
    }

    #[test]
    fn solid_cache_rejects_corrupt_bvh_indices() {
        let path = std::env::temp_dir().join(format!("heaven-solid-corrupt-{}.heav", std::process::id()));
        let tri = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(Vec3::from_array);
        let write = |nodes: &[Node], tris: &[Triangle]| {
            let mut w = heaven_asset::blob::Writer::default();
            w.put("nodes", "u32x8", nodes);
            w.put("triangles", "f32x9", tris);
            w.save(&path, SOLID_CACHE_MAGIC, &SolidCacheHeader { low: [0.0; 3], high: [1.0; 3] }).unwrap();
        };
        // Out-of-bounds child index.
        write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 99, count: 0 }], &[tri]);
        assert!(load_solid_cache(&path).is_none());
        // Cyclic self-referencing internal node.
        write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 0 }, Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 1 }], &[tri]);
        assert!(load_solid_cache(&path).is_none());
        // Out-of-bounds leaf triangle range.
        write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 5 }], &[tri]);
        assert!(load_solid_cache(&path).is_none());
        // Valid single-leaf tree loads cleanly.
        write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 1 }], &[tri]);
        assert!(load_solid_cache(&path).is_some());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn solid_cache_does_not_persist_when_origin_changes_before_or_during_fetch() {
        let folder = std::env::temp_dir().join(format!("heaven-solid-origin-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let _cache = crate::tests::TestCacheGuard::new(folder.join("cache"));

        let mut big_tris = Vec::with_capacity(1152);
        for y in 0..24 {
            for x in 0..24 {
                let (x0, y0) = (x as f32 * 0.08 - 0.96, y as f32 * 0.08 - 0.96);
                let (x1, y1) = (x0 + 0.08, y0 + 0.08);
                big_tris.push([vec3(x0, y0, 0.0), vec3(x1, y0, 0.0), vec3(x1, y1, 0.0)]);
                big_tris.push([vec3(x0, y0, 0.0), vec3(x1, y1, 0.0), vec3(x0, y1, 0.0)]);
            }
        }

        // Case 1: Origin switches to a local override AFTER registration and BEFORE first fetch.
        let shared_src = (folder.join("shared/mesh1.heav"), "v1".to_owned());
        let local_src = (folder.join("local/mesh1.heav"), "v1".to_owned());
        let current = Arc::new(Mutex::new(shared_src.clone()));
        let cur_cb = Arc::clone(&current);
        let tris1 = big_tris.clone();
        let mut s1 = Solids::common(Arc::new(move |_| Some(tris1.clone())), Arc::new(move |_| Some(cur_cb.lock().unwrap().clone())));
        s1.stand("m1", Affine3A::IDENTITY, (Vec3::splat(-1.0), Vec3::splat(1.0)), false);
        s1.ready();
        *current.lock().unwrap() = local_src;
        assert!(s1.ray(vec3(0.0, 0.0, 2.0), vec3(0.0, 0.0, -2.0), &|_| false).is_some());
        assert!(!solid_cache_path(&shared_src).exists(), "local override geometry must never be persisted under shared cache key");

        // Case 2: Origin switches DURING fetch.
        let shared_src2 = (folder.join("shared/mesh2.heav"), "v1".to_owned());
        let local_src2 = (folder.join("local/mesh2.heav"), "v1".to_owned());
        let current2 = Arc::new(Mutex::new(shared_src2.clone()));
        let cur_cb2 = Arc::clone(&current2);
        let cur_fetch = Arc::clone(&current2);
        let tris2 = big_tris;
        let mut s2 = Solids::common(
            Arc::new(move |_| {
                *cur_fetch.lock().unwrap() = local_src2.clone();
                Some(tris2.clone())
            }),
            Arc::new(move |_| Some(cur_cb2.lock().unwrap().clone())),
        );
        s2.stand("m2", Affine3A::IDENTITY, (Vec3::splat(-1.0), Vec3::splat(1.0)), false);
        s2.ready();
        assert!(s2.ray(vec3(0.0, 0.0, 2.0), vec3(0.0, 0.0, -2.0), &|_| false).is_some());
        assert!(!solid_cache_path(&shared_src2).exists(), "in-flight override must prevent persisting under old shared cache key");

        let _ = std::fs::remove_dir_all(&folder);
    }
}
