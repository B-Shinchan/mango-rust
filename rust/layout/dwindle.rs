use smithay::utils::{Logical, Point, Rectangle, Size};

use crate::config::LayoutConfig;

const MIN_SPLIT_RATIO: f32 = 0.05;
const MAX_SPLIT_RATIO: f32 = 0.95;
const MIN_MANUAL_RATIO: f32 = 0.001;
const MAX_MANUAL_RATIO: f32 = 0.999;

/// Requested split orientation override on a single Dwindle leaf (`dwindle_set_split_direction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitDirectionMode {
    Toggle,
    Horizontal,
    Vertical,
}

/// Edge selection for pointer-drag resizing (`dwindle.c:418-484`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DwindleEdge {
    Left,
    Right,
    Up,
    Down,
}

impl DwindleEdge {
    const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Up, Self::Down];

    fn is_horizontal(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    fn takes_first_branch(self) -> bool {
        matches!(self, Self::Right | Self::Down)
    }
}

#[derive(Clone, Debug)]
struct DwindleLeaf {
    client_id: u64,
    custom_leaf_split_h: bool,
}

#[derive(Clone, Debug)]
struct DwindleSplit {
    node_id: u64,
    split_h: bool,
    split_locked: bool,
    custom_leaf_split_h: bool,
    ratio: f32,
    drag_init_ratio: f32,
    container: Rectangle<i32, Logical>,
    first: DwindleNode,
    second: DwindleNode,
}

#[derive(Clone, Debug)]
enum DwindleNode {
    Leaf(DwindleLeaf),
    Split(Box<DwindleSplit>),
}

impl DwindleNode {
    fn new_leaf(client_id: u64, custom_leaf_split_h: bool) -> Self {
        Self::Leaf(DwindleLeaf {
            client_id,
            custom_leaf_split_h,
        })
    }

    fn is_split(&self) -> bool {
        matches!(self, Self::Split(_))
    }

    fn custom_leaf_split_h(&self) -> bool {
        match self {
            Self::Leaf(leaf) => leaf.custom_leaf_split_h,
            Self::Split(split) => split.custom_leaf_split_h,
        }
    }

    fn contains(&self, client_id: u64) -> bool {
        match self {
            Self::Leaf(leaf) => leaf.client_id == client_id,
            Self::Split(split) => {
                split.first.contains(client_id) || split.second.contains(client_id)
            }
        }
    }

    fn first_leaf_id(&self) -> u64 {
        let mut node = self;
        while let Self::Split(split) = node {
            node = &split.first;
        }
        match node {
            Self::Leaf(leaf) => leaf.client_id,
            Self::Split(_) => unreachable!("loop exits at leaf"),
        }
    }

    fn collect_leaf_ids(&self, out: &mut Vec<u64>) {
        match self {
            Self::Leaf(leaf) => out.push(leaf.client_id),
            Self::Split(split) => {
                split.first.collect_leaf_ids(out);
                split.second.collect_leaf_ids(out);
            }
        }
    }

    fn find_leaf_path(&self, client_id: u64, path: &mut Vec<bool>) -> bool {
        match self {
            Self::Leaf(leaf) => leaf.client_id == client_id,
            Self::Split(split) => {
                path.push(true);
                if split.first.find_leaf_path(client_id, path) {
                    return true;
                }
                path.pop();
                path.push(false);
                if split.second.find_leaf_path(client_id, path) {
                    return true;
                }
                path.pop();
                false
            }
        }
    }

    fn find_split_path(&self, split_id: u64, path: &mut Vec<bool>) -> bool {
        let Self::Split(split) = self else {
            return false;
        };
        if split.node_id == split_id {
            return true;
        }
        path.push(true);
        if split.first.find_split_path(split_id, path) {
            return true;
        }
        path.pop();
        path.push(false);
        if split.second.find_split_path(split_id, path) {
            return true;
        }
        path.pop();
        false
    }

    fn count_block_items(&self, split_h: bool) -> usize {
        match self {
            Self::Split(split) if split.split_h == split_h => {
                split.first.count_block_items(split_h) + split.second.count_block_items(split_h)
            }
            _ => 1,
        }
    }

    fn leaf_mut(&mut self, path: &[bool]) -> Option<&mut DwindleLeaf> {
        match (self, path.split_first()) {
            (Self::Leaf(leaf), None) => Some(leaf),
            (Self::Split(split), Some((&go_first, rest))) => {
                if go_first {
                    split.first.leaf_mut(rest)
                } else {
                    split.second.leaf_mut(rest)
                }
            }
            _ => None,
        }
    }

    fn split_ref(&self, path: &[bool]) -> Option<&DwindleSplit> {
        match (self, path.split_first()) {
            (Self::Split(split), None) => Some(split),
            (Self::Split(split), Some((&go_first, rest))) => {
                if go_first {
                    split.first.split_ref(rest)
                } else {
                    split.second.split_ref(rest)
                }
            }
            _ => None,
        }
    }

    fn split_mut(&mut self, path: &[bool]) -> Option<&mut DwindleSplit> {
        match (self, path.split_first()) {
            (Self::Split(split), None) => Some(split),
            (Self::Split(split), Some((&go_first, rest))) => {
                if go_first {
                    split.first.split_mut(rest)
                } else {
                    split.second.split_mut(rest)
                }
            }
            _ => None,
        }
    }

    fn clear_split_container(&mut self) {
        if let Self::Split(split) = self {
            split.container.size = Size::from((0, 0));
        }
    }

    fn assign(
        &mut self,
        area: Rectangle<i32, Logical>,
        gap_h: i32,
        gap_v: i32,
        out: &mut Vec<(u64, Rectangle<i32, Logical>)>,
    ) {
        match self {
            Self::Leaf(leaf) => {
                let boxed = Rectangle::new(
                    area.loc,
                    Size::from((area.size.w.max(1), area.size.h.max(1))),
                );
                out.push((leaf.client_id, boxed));
            }
            Self::Split(split) => {
                if !split.split_locked && split.container.size == Size::from((0, 0)) {
                    split.split_h = area.size.w >= area.size.h;
                }
                split.container = area;
                let (first_area, second_area) =
                    split_box(area, split.split_h, split.ratio, gap_h, gap_v);
                split.first.assign(first_area, gap_h, gap_v, out);
                split.second.assign(second_area, gap_h, gap_v, out);
            }
        }
    }
}

/// Persistent per-(output, tag) binary split tree implementing Mango's `dwindle` layout (`src/layout/dwindle.c`).
#[derive(Clone, Debug, Default)]
pub struct DwindleTree {
    root: Option<DwindleNode>,
    next_node_id: u64,
    locked_h_split_id: Option<u64>,
    locked_v_split_id: Option<u64>,
    drag_origin: Option<Point<f64, Logical>>,
}

impl DwindleTree {
    /// Creates an empty Dwindle tree.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when the tree has no mapped leaves.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// Returns `true` if `client_id` is currently a leaf in this tree.
    #[must_use]
    pub fn contains(&self, client_id: u64) -> bool {
        self.root
            .as_ref()
            .is_some_and(|root| root.contains(client_id))
    }

    /// Returns the first leaf ID (leftmost child), matching `dwindle_first_leaf`.
    #[must_use]
    pub fn first_leaf_id(&self) -> Option<u64> {
        self.root.as_ref().map(DwindleNode::first_leaf_id)
    }

    /// Synchronizes visible clients into the binary tree and computes layout rectangles (`dwindle.c:678-771`).
    #[allow(clippy::too_many_arguments)]
    pub fn sync_and_arrange(
        &mut self,
        area: Rectangle<i32, Logical>,
        gap_h: i32,
        gap_v: i32,
        visible: &[(u64, Rectangle<i32, Logical>)],
        focused_id: Option<u64>,
        prev_focused_id: Option<u64>,
        cursor: Point<f64, Logical>,
        cfg: &LayoutConfig,
    ) -> Vec<(u64, Rectangle<i32, Logical>)> {
        if visible.is_empty() || area.size.w <= 0 || area.size.h <= 0 {
            return Vec::new();
        }

        let mut existing_leaves = Vec::new();
        if let Some(root) = &self.root {
            root.collect_leaf_ids(&mut existing_leaves);
        }
        for id in existing_leaves {
            if !visible.iter().any(|(vis_id, _)| *vis_id == id) {
                self.remove(id, cfg);
            }
        }

        // Match `dwindle.c:745-750`: prefer a focused anchor that already lives in the tree,
        // falling back to previously focused or the first visible client.
        let mut focus_anchor = focused_id
            .filter(|id| self.contains(*id))
            .or_else(|| prev_focused_id.filter(|id| self.contains(*id)))
            .or(focused_id)
            .or_else(|| Some(visible[0].0));

        let ratio = cfg.dwindle_split_ratio;
        for &(vis_id, _) in visible {
            if !self.contains(vis_id) {
                let focus_geom = focus_anchor.and_then(|anchor| {
                    visible
                        .iter()
                        .find(|(id, _)| *id == anchor)
                        .map(|(_, rect)| *rect)
                });
                self.insert_with_config(
                    vis_id,
                    focus_anchor,
                    focus_geom.unwrap_or_default(),
                    cursor,
                    ratio,
                    cfg,
                );
                if focus_anchor.is_none() {
                    focus_anchor = Some(vis_id);
                }
            }
        }

        self.assign(area, gap_h, gap_v)
    }

    /// Recomputes container boxes and leaf geometry without inserting/removing clients.
    pub fn assign(
        &mut self,
        area: Rectangle<i32, Logical>,
        gap_h: i32,
        gap_v: i32,
    ) -> Vec<(u64, Rectangle<i32, Logical>)> {
        let Some(root) = &mut self.root else {
            return Vec::new();
        };
        if area.size.w <= 0 || area.size.h <= 0 {
            return Vec::new();
        }
        let mut out = Vec::new();
        root.assign(area, gap_h, gap_v, &mut out);
        out
    }

    /// Inserts a client relative to `focused_id` using the configured Dwindle split options (`dwindle.c:588-676`).
    pub fn insert_with_config(
        &mut self,
        new_id: u64,
        focused_id: Option<u64>,
        focused_geom: Rectangle<i32, Logical>,
        cursor: Point<f64, Logical>,
        default_ratio: f32,
        cfg: &LayoutConfig,
    ) {
        if self.contains(new_id) {
            return;
        }
        if self.root.is_none() {
            self.root = Some(DwindleNode::new_leaf(new_id, true));
            return;
        }

        let target_id = focused_id
            .filter(|id| self.contains(*id))
            .or_else(|| self.first_leaf_id())
            .expect("non-empty tree has a first leaf");

        let fg = if focused_geom.size.w > 0 && focused_geom.size.h > 0 {
            focused_geom
        } else {
            self.leaf_parent_container(target_id)
                .unwrap_or(focused_geom)
        };
        let fcx = f64::from(fg.loc.x) + f64::from(fg.size.w) * 0.5;
        let fcy = f64::from(fg.loc.y) + f64::from(fg.size.h) * 0.5;

        let (mut split_h, mut as_first, mut lock) = if cfg.dwindle_smart_split {
            let half_w = f64::from(fg.size.w) * 0.5;
            let half_h = f64::from(fg.size.h) * 0.5;
            let nx = if half_w.abs() > f64::EPSILON {
                (cursor.x - fcx) / half_w
            } else {
                0.0
            };
            let ny = if half_h.abs() > f64::EPSILON {
                (cursor.y - fcy) / half_h
            } else {
                0.0
            };
            if ny.abs() > nx.abs() {
                (false, ny < 0.0, true)
            } else {
                (true, nx < 0.0, true)
            }
        } else {
            let likely_h = fg.size.w >= fg.size.h;
            let first = if likely_h {
                match cfg.dwindle_horizontal_split {
                    0 => cursor.x < fcx,
                    mode => mode == 2,
                }
            } else {
                match cfg.dwindle_vertical_split {
                    0 => cursor.y < fcy,
                    mode => mode == 2,
                }
            };
            (likely_h, first, false)
        };

        let mut ratio = default_ratio;
        let mut target_path = Vec::new();
        self.root
            .as_ref()
            .expect("checked non-empty")
            .find_leaf_path(target_id, &mut target_path);

        if cfg.dwindle_manual_split {
            let custom_split_h = self
                .root
                .as_ref()
                .and_then(|root| node_ref(root, &target_path))
                .is_none_or(DwindleNode::custom_leaf_split_h);
            split_h = custom_split_h;
            lock = true;
            as_first = false;

            if let Some(root) = &self.root {
                let (chain, ratios) = collect_block_chain(root, &target_path, split_h);
                let n_old = if chain.len() > 1 {
                    let block_root_path = &chain[chain.len() - 1];
                    node_ref(root, block_root_path)
                        .map_or(1, |node| node.count_block_items(split_h))
                } else {
                    1
                };
                let n = (n_old + 1) as f32;
                let p_target_old = ratios[0];
                let p_split_new = p_target_old * (n - 1.0) / n + 1.0 / n;
                let denom = p_split_new.max(1e-5);
                ratio = if as_first {
                    (1.0 / n) / denom
                } else {
                    (p_target_old * (n - 1.0) / n) / denom
                }
                .clamp(MIN_MANUAL_RATIO, MAX_MANUAL_RATIO);
            }
        }

        self.insert(
            new_id,
            Some(target_id),
            ratio,
            as_first,
            split_h,
            lock,
            cfg.dwindle_manual_split,
        );
    }

    /// Low-level binary-tree insertion splitting `focused_id` (or first leaf), matching `dwindle_insert`.
    #[allow(clippy::too_many_arguments)]
    pub fn insert(
        &mut self,
        new_id: u64,
        focused_id: Option<u64>,
        ratio: f32,
        as_first: bool,
        split_h: bool,
        lock: bool,
        manual_split: bool,
    ) {
        if self.contains(new_id) {
            return;
        }
        let Some(root) = self.root.take() else {
            self.root = Some(DwindleNode::new_leaf(new_id, true));
            return;
        };

        let target_id = focused_id
            .filter(|id| root.contains(*id))
            .unwrap_or_else(|| root.first_leaf_id());
        let mut target_path = Vec::new();
        let found = root.find_leaf_path(target_id, &mut target_path);
        debug_assert!(found, "target_id must exist in root");

        let mut root = root;
        if manual_split {
            let (chain, ratios) = collect_block_chain(&root, &target_path, split_h);
            let n_old = if chain.len() > 1 {
                node_ref(&root, &chain[chain.len() - 1])
                    .map_or(1, |node| node.count_block_items(split_h))
            } else {
                1
            };
            let n = (n_old + 1) as f32;
            for i in (1..chain.len()).rev() {
                let p_s = ratios[i];
                let s_path = &chain[i];
                let child_went_first = target_path[s_path.len()];
                if let Some(split) = root.split_mut(s_path) {
                    let p_first = p_s * split.ratio;
                    let p_s_new = (p_s * (n - 1.0) / n + 1.0 / n).max(1e-5);
                    let p_first_new = if child_went_first {
                        p_first * (n - 1.0) / n + 1.0 / n
                    } else {
                        p_first * (n - 1.0) / n
                    };
                    split.ratio = (p_first_new / p_s_new).clamp(MIN_MANUAL_RATIO, MAX_MANUAL_RATIO);
                }
            }
        }

        let node_id = self.alloc_node_id();
        replace_node_at_path(&mut root, &target_path, |target_node| {
            let inherit_custom = target_node.custom_leaf_split_h();
            let new_leaf = DwindleNode::new_leaf(new_id, inherit_custom);
            let (first, second) = if as_first {
                (new_leaf, target_node)
            } else {
                (target_node, new_leaf)
            };
            DwindleNode::Split(Box::new(DwindleSplit {
                node_id,
                split_h,
                split_locked: lock,
                custom_leaf_split_h: inherit_custom,
                ratio,
                drag_init_ratio: ratio,
                container: Rectangle::default(),
                first,
                second,
            }))
        });
        self.root = Some(root);
    }

    /// Removes `client_id` from the tree, rolling back manual split ratios and promoting its sibling (`dwindle_remove`).
    pub fn remove(&mut self, client_id: u64, cfg: &LayoutConfig) -> bool {
        let Some(mut root) = self.root.take() else {
            return false;
        };
        let mut leaf_path = Vec::new();
        if !root.find_leaf_path(client_id, &mut leaf_path) {
            self.root = Some(root);
            return false;
        }

        let Some(&leaf_is_first) = leaf_path.last() else {
            // Single-leaf root removed: tree becomes empty.
            return true;
        };
        let parent_path = &leaf_path[..leaf_path.len() - 1];
        let parent_split_id = root.split_ref(parent_path).map(|s| s.node_id);
        let parent_split_h = root.split_ref(parent_path).is_some_and(|s| s.split_h);
        if parent_split_id == self.locked_h_split_id {
            self.locked_h_split_id = None;
        }
        if parent_split_id == self.locked_v_split_id {
            self.locked_v_split_id = None;
        }

        if cfg.dwindle_manual_split {
            let (chain, ratios) = collect_block_chain(&root, &leaf_path, parent_split_h);
            // `chain[0]` is leaf, `chain[1]` is `parent`. Redistribute across ancestors `chain[2..]`.
            if chain.len() > 2 {
                let p_del = ratios[0].min(0.999);
                for i in (2..chain.len()).rev() {
                    let s_path = &chain[i];
                    let p_s = ratios[i];
                    let child_went_first = leaf_path[s_path.len()];
                    if let Some(split) = root.split_mut(s_path) {
                        let p_first = p_s * split.ratio;
                        let denom = (p_s - p_del).max(0.0001);
                        split.ratio = if child_went_first {
                            (p_first - p_del) / denom
                        } else {
                            p_first / denom
                        }
                        .clamp(MIN_MANUAL_RATIO, MAX_MANUAL_RATIO);
                    }
                }
            }
        }

        replace_node_at_path(&mut root, parent_path, |parent_node| {
            let DwindleNode::Split(parent_split) = parent_node else {
                unreachable!("parent path always addresses a split node");
            };
            let mut sibling = if leaf_is_first {
                parent_split.second
            } else {
                parent_split.first
            };
            if !sibling.is_split() || (!cfg.dwindle_preserve_split && !cfg.dwindle_smart_split) {
                sibling.clear_split_container();
            }
            sibling
        });

        self.root = Some(root);
        true
    }

    /// Replaces `old_id` with `new_id` in place while removing any pre-existing `new_id` leaf (`dwindle_replace_client_in_tag`).
    pub fn replace_client(&mut self, old_id: u64, new_id: u64, cfg: &LayoutConfig) -> bool {
        if old_id == new_id || !self.contains(old_id) {
            return false;
        }
        self.remove(new_id, cfg);
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut path = Vec::new();
        if !root.find_leaf_path(old_id, &mut path) {
            return false;
        }
        if let Some(leaf) = root.leaf_mut(&path) {
            leaf.client_id = new_id;
            return true;
        }
        false
    }

    /// Adjusts the nearest horizontal and/or vertical split ancestor ratio by pixel deltas (`dwindle_resize_client_step`).
    pub fn resize_step(&mut self, client_id: u64, dx: i32, dy: i32) -> bool {
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut leaf_path = Vec::new();
        if !root.find_leaf_path(client_id, &mut leaf_path) || leaf_path.is_empty() {
            return false;
        }

        let mut h_path: Option<Vec<bool>> = None;
        let mut v_path: Option<Vec<bool>> = None;
        for depth in (0..leaf_path.len()).rev() {
            let ancestor = &leaf_path[..depth];
            if let Some(split) = root.split_ref(ancestor) {
                if split.split_h && h_path.is_none() {
                    h_path = Some(ancestor.to_vec());
                } else if !split.split_h && v_path.is_none() {
                    v_path = Some(ancestor.to_vec());
                }
                if h_path.is_some() && v_path.is_some() {
                    break;
                }
            }
        }
        if h_path.is_none() && v_path.is_none() {
            return false;
        }

        let mut changed = false;
        if let Some(path) = h_path
            && dx != 0
            && let Some(split) = root.split_mut(&path)
        {
            let cw = split.container.size.w.max(1) as f32;
            split.ratio = (split.ratio + dx as f32 / cw).clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
            changed = true;
        }
        if let Some(path) = v_path
            && dy != 0
            && let Some(split) = root.split_mut(&path)
        {
            let ch = split.container.size.h.max(1) as f32;
            split.ratio = (split.ratio + dy as f32 / ch).clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
            changed = true;
        }
        changed
    }

    /// Starts pointer-drag resize locking the nearest movable H/V ancestors (`dwindle_resize_client` initial pass).
    pub fn begin_drag_resize(
        &mut self,
        client_id: u64,
        client_geom: Rectangle<i32, Logical>,
        cursor: Point<f64, Logical>,
    ) -> bool {
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut leaf_path = Vec::new();
        if !root.find_leaf_path(client_id, &mut leaf_path) {
            return false;
        }

        self.locked_h_split_id = None;
        self.locked_v_split_id = None;
        self.drag_origin = Some(cursor);

        let distances = [
            cursor.x - f64::from(client_geom.loc.x),
            f64::from(client_geom.loc.x + client_geom.size.w) - cursor.x,
            cursor.y - f64::from(client_geom.loc.y),
            f64::from(client_geom.loc.y + client_geom.size.h) - cursor.y,
        ];

        let mut best_h_dist = f64::INFINITY;
        let mut best_v_dist = f64::INFINITY;
        let mut h_path: Option<Vec<bool>> = None;
        let mut v_path: Option<Vec<bool>> = None;

        for (&edge, &dist) in DwindleEdge::ALL.iter().zip(&distances) {
            let Some(ancestor_path) = find_resize_path_for_edge(root, &leaf_path, edge) else {
                continue;
            };
            if edge.is_horizontal() {
                if h_path.is_none() || dist < best_h_dist {
                    h_path = Some(ancestor_path);
                    best_h_dist = dist;
                }
            } else if v_path.is_none() || dist < best_v_dist {
                v_path = Some(ancestor_path);
                best_v_dist = dist;
            }
        }

        if let Some(path) = &h_path
            && let Some(split) = root.split_mut(path)
        {
            split.drag_init_ratio = split.ratio;
            self.locked_h_split_id = Some(split.node_id);
        }
        if let Some(path) = &v_path
            && let Some(split) = root.split_mut(path)
        {
            split.drag_init_ratio = split.ratio;
            self.locked_v_split_id = Some(split.node_id);
        }

        self.locked_h_split_id.is_some() || self.locked_v_split_id.is_some()
    }

    /// Updates locked split ratios while dragging the pointer (`dwindle_resize_client` motion pass).
    pub fn update_drag_resize(&mut self, cursor: Point<f64, Logical>) -> bool {
        let Some(origin) = self.drag_origin else {
            return false;
        };
        let Some(root) = &mut self.root else {
            return false;
        };

        let mut updated = false;
        if let Some(h_id) = self.locked_h_split_id {
            let mut path = Vec::new();
            if root.find_split_path(h_id, &mut path)
                && let Some(split) = root.split_mut(&path)
            {
                let size = split.container.size.w.max(1) as f32;
                let offset = (cursor.x - origin.x) as f32;
                split.ratio =
                    (split.drag_init_ratio + offset / size).clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                updated = true;
            }
        }
        if let Some(v_id) = self.locked_v_split_id {
            let mut path = Vec::new();
            if root.find_split_path(v_id, &mut path)
                && let Some(split) = root.split_mut(&path)
            {
                let size = split.container.size.h.max(1) as f32;
                let offset = (cursor.y - origin.y) as f32;
                split.ratio =
                    (split.drag_init_ratio + offset / size).clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                updated = true;
            }
        }
        updated
    }

    /// Clears active pointer-drag lock state.
    pub fn end_drag_resize(&mut self) {
        self.locked_h_split_id = None;
        self.locked_v_split_id = None;
        self.drag_origin = None;
    }

    /// Swaps two leaf IDs inside the same Dwindle tree (`dwindle_swap_clients`).
    pub fn swap_clients(&mut self, id1: u64, id2: u64) -> bool {
        if id1 == id2 {
            return false;
        }
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut p1 = Vec::new();
        let mut p2 = Vec::new();
        if !root.find_leaf_path(id1, &mut p1) || !root.find_leaf_path(id2, &mut p2) {
            return false;
        }
        if let Some(l1) = root.leaf_mut(&p1) {
            l1.client_id = id2;
        }
        if let Some(l2) = root.leaf_mut(&p2) {
            l2.client_id = id1;
        }
        true
    }

    /// Moves `client_id` next to `target_id` (swapping direct siblings or removing + re-inserting locked) (`dwindle_move_next_to`).
    pub fn move_next_to(
        &mut self,
        client_id: u64,
        target_id: u64,
        target_geom: Rectangle<i32, Logical>,
        client_center: Point<i32, Logical>,
        ratio: f32,
        cfg: &LayoutConfig,
    ) -> bool {
        if client_id == target_id {
            return false;
        }
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut c_path = Vec::new();
        let mut t_path = Vec::new();
        if !root.find_leaf_path(client_id, &mut c_path)
            || !root.find_leaf_path(target_id, &mut t_path)
        {
            return false;
        }

        if let Some(c_parent) = c_path.len().checked_sub(1).map(|n| &c_path[..n])
            && t_path.len() == c_path.len()
            && &t_path[..t_path.len() - 1] == c_parent
            && let Some(split) = root.split_mut(c_parent)
        {
            std::mem::swap(&mut split.first, &mut split.second);
            return true;
        }

        let mut area = target_geom;
        if let Some(c_parent_path) = c_path.len().checked_sub(1).map(|n| &c_path[..n])
            && let Some(&c_is_first) = c_path.last()
            && let Some(parent_split) = root.split_ref(c_parent_path)
        {
            let sibling = if c_is_first {
                &parent_split.second
            } else {
                &parent_split.first
            };
            if parent_split.container.size.w > 0
                && parent_split.container.size.h > 0
                && sibling.contains(target_id)
            {
                area = parent_split.container;
            }
        }

        let split_h = area.size.w >= area.size.h;
        let as_first = if split_h {
            client_center.x < target_geom.loc.x + target_geom.size.w / 2
        } else {
            client_center.y < target_geom.loc.y + target_geom.size.h / 2
        };

        self.remove(client_id, cfg);
        self.insert(
            client_id,
            Some(target_id),
            ratio,
            as_first,
            split_h,
            true,
            cfg.dwindle_manual_split,
        );
        true
    }

    /// Sets or toggles a leaf's future split orientation (`dwindle_set_split_direction`).
    pub fn set_split_direction(&mut self, client_id: u64, mode: SplitDirectionMode) -> bool {
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut path = Vec::new();
        if !root.find_leaf_path(client_id, &mut path) {
            return false;
        }
        let Some(leaf) = root.leaf_mut(&path) else {
            return false;
        };
        leaf.custom_leaf_split_h = match mode {
            SplitDirectionMode::Toggle => !leaf.custom_leaf_split_h,
            SplitDirectionMode::Horizontal => true,
            SplitDirectionMode::Vertical => false,
        };
        true
    }

    /// Toggles and locks the parent split orientation of `client_id` (`dwindle_toggle_current_split`).
    pub fn toggle_current_split(&mut self, client_id: u64) -> bool {
        let Some(root) = &mut self.root else {
            return false;
        };
        let mut path = Vec::new();
        if !root.find_leaf_path(client_id, &mut path) || path.is_empty() {
            return false;
        }
        let parent_path = &path[..path.len() - 1];
        let Some(parent) = root.split_mut(parent_path) else {
            return false;
        };
        parent.split_h = !parent.split_h;
        parent.split_locked = true;
        true
    }

    /// Returns leaf IDs in the directly attached sibling subtree when `lca(sc, fc) == fc.parent` (`client.c:1453`).
    #[must_use]
    pub fn focus_block_clients(&self, sc_id: u64, fc_id: u64) -> Option<Vec<u64>> {
        if sc_id == fc_id {
            return None;
        }
        let root = self.root.as_ref()?;
        let mut sc_path = Vec::new();
        let mut fc_path = Vec::new();
        if !root.find_leaf_path(sc_id, &mut sc_path) || !root.find_leaf_path(fc_id, &mut fc_path) {
            return None;
        }
        let fc_parent_len = fc_path.len().checked_sub(1)?;
        let lca_len = sc_path
            .iter()
            .zip(&fc_path)
            .take_while(|(a, b)| a == b)
            .count();
        if lca_len != fc_parent_len {
            return None;
        }
        let parent = root.split_ref(&fc_path[..fc_parent_len])?;
        let branch = if fc_path[fc_parent_len] {
            &parent.second
        } else {
            &parent.first
        };
        if !branch.is_split() {
            return None;
        }
        let mut ids = Vec::new();
        branch.collect_leaf_ids(&mut ids);
        Some(ids)
    }

    #[cfg(test)]
    pub(crate) fn leaf_custom_split_h(&self, client_id: u64) -> Option<bool> {
        let root = self.root.as_ref()?;
        let mut path = Vec::new();
        root.find_leaf_path(client_id, &mut path).then_some(())?;
        match node_ref(root, &path) {
            Some(DwindleNode::Leaf(leaf)) => Some(leaf.custom_leaf_split_h),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn root_split_info(&self) -> Option<(bool, bool, f32)> {
        match self.root.as_ref()? {
            DwindleNode::Split(s) => Some((s.split_h, s.split_locked, s.ratio)),
            DwindleNode::Leaf(_) => None,
        }
    }

    fn alloc_node_id(&mut self) -> u64 {
        self.next_node_id += 1;
        self.next_node_id
    }

    fn leaf_parent_container(&self, client_id: u64) -> Option<Rectangle<i32, Logical>> {
        let root = self.root.as_ref()?;
        let mut path = Vec::new();
        if !root.find_leaf_path(client_id, &mut path) || path.is_empty() {
            return None;
        }
        root.split_ref(&path[..path.len() - 1])
            .map(|split| split.container)
    }
}

fn node_ref<'a>(mut node: &'a DwindleNode, path: &[bool]) -> Option<&'a DwindleNode> {
    for &go_first in path {
        let DwindleNode::Split(split) = node else {
            return None;
        };
        node = if go_first {
            &split.first
        } else {
            &split.second
        };
    }
    Some(node)
}

fn replace_node_at_path<F>(root: &mut DwindleNode, path: &[bool], transform: F)
where
    F: FnOnce(DwindleNode) -> DwindleNode,
{
    if let Some((&go_first, rest)) = path.split_first() {
        if let DwindleNode::Split(split) = root {
            let branch = if go_first {
                &mut split.first
            } else {
                &mut split.second
            };
            replace_node_at_path(branch, rest, transform);
        }
    } else {
        let placeholder = DwindleNode::new_leaf(0, true);
        let owned = std::mem::replace(root, placeholder);
        *root = transform(owned);
    }
}

fn find_resize_path_for_edge(
    root: &DwindleNode,
    leaf_path: &[bool],
    edge: DwindleEdge,
) -> Option<Vec<bool>> {
    let want_h = edge.is_horizontal();
    let want_first_branch = edge.takes_first_branch();
    for depth in (0..leaf_path.len()).rev() {
        let ancestor = &leaf_path[..depth];
        let split = root.split_ref(ancestor)?;
        if split.split_h != want_h {
            continue;
        }
        if leaf_path[depth] == want_first_branch {
            return Some(ancestor.to_vec());
        }
    }
    None
}

/// Collects `[leaf, parent, ..., block_root]` paths and each node's share `p[i]` within the `split_h` block.
fn collect_block_chain(
    root: &DwindleNode,
    leaf_path: &[bool],
    split_h: bool,
) -> (Vec<Vec<bool>>, Vec<f32>) {
    let mut chain = vec![leaf_path.to_vec()];
    for depth in (0..leaf_path.len()).rev() {
        let ancestor = &leaf_path[..depth];
        if let Some(split) = root.split_ref(ancestor)
            && split.split_h == split_h
        {
            chain.push(ancestor.to_vec());
        } else {
            break;
        }
    }

    let mut ratios = vec![1.0_f32; chain.len()];
    for i in (1..chain.len()).rev() {
        let s_path = &chain[i];
        let child_went_first = leaf_path[s_path.len()];
        let split_ratio = root.split_ref(s_path).map_or(0.5, |s| s.ratio);
        ratios[i - 1] = if child_went_first {
            ratios[i] * split_ratio
        } else {
            ratios[i] * (1.0 - split_ratio)
        };
    }
    (chain, ratios)
}

fn split_box(
    area: Rectangle<i32, Logical>,
    split_h: bool,
    ratio: f32,
    gap_h: i32,
    gap_v: i32,
) -> (Rectangle<i32, Logical>, Rectangle<i32, Logical>) {
    if split_h {
        let (x1, w1, x2, w2) = split_axis(area.loc.x, area.size.w, gap_h, ratio);
        (
            Rectangle::new((x1, area.loc.y).into(), (w1, area.size.h).into()),
            Rectangle::new((x2, area.loc.y).into(), (w2, area.size.h).into()),
        )
    } else {
        let (y1, h1, y2, h2) = split_axis(area.loc.y, area.size.h, gap_v, ratio);
        (
            Rectangle::new((area.loc.x, y1).into(), (area.size.w, h1).into()),
            Rectangle::new((area.loc.x, y2).into(), (area.size.w, h2).into()),
        )
    }
}

fn split_axis(origin: i32, span: i32, gap: i32, ratio: f32) -> (i32, i32, i32, i32) {
    let gap = gap.max(0);
    if span >= gap + 2 {
        let raw_first = (span as f32 * ratio) as i32 - gap / 2;
        let first_span = raw_first.clamp(1, span - gap - 1);
        let second_origin = origin + first_span + gap;
        let second_span = span - first_span - gap;
        (origin, first_span, second_origin, second_span)
    } else if span >= 2 {
        let first_span = ((span as f32 * ratio).round() as i32).clamp(1, span - 1);
        let second_origin = origin + first_span;
        let second_span = span - first_span;
        (origin, first_span, second_origin, second_span)
    } else {
        let clamped = span.max(1);
        (origin, clamped, origin, clamped)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area_1080p() -> Rectangle<i32, Logical> {
        Rectangle::new((10, 10).into(), (1900, 1060).into())
    }

    fn rect_for(rects: &[(u64, Rectangle<i32, Logical>)], id: u64) -> Rectangle<i32, Logical> {
        rects
            .iter()
            .find(|(cid, _)| *cid == id)
            .expect("client geometry present")
            .1
    }

    #[test]
    fn portrait_nested_output_splits_top_then_left_on_batch_insert() {
        // 954x1038 host window, ten-pixel outer gaps, five-pixel inner gaps.
        let area = Rectangle::new((10, 10).into(), (934, 1018).into());
        let cfg = LayoutConfig {
            dwindle_split_ratio: 0.5,
            ..Default::default()
        };
        let mut tree = DwindleTree::new();
        let windows = [(1, area), (2, area), (3, area)];
        let rects = tree.sync_and_arrange(
            area,
            5,
            5,
            &windows,
            Some(1),
            None,
            Point::from((0.0, 0.0)),
            &cfg,
        );
        assert_eq!(
            rect_for(&rects, 1),
            Rectangle::new((10, 10).into(), (465, 507).into())
        );
        assert_eq!(
            rect_for(&rects, 2),
            Rectangle::new((10, 522).into(), (934, 506).into())
        );
        assert_eq!(
            rect_for(&rects, 3),
            Rectangle::new((480, 10).into(), (464, 507).into())
        );
    }

    #[test]
    fn incremental_open_splits_focused_branch_and_honors_split_ratio_and_directions() {
        let cfg = LayoutConfig {
            dwindle_split_ratio: 0.6,
            ..LayoutConfig::default()
        };
        let mut tree = DwindleTree::new();
        let cursor = Point::from((0.0, 0.0));
        let area = area_1080p();

        // 1 -> sole window fills area.
        let r1 = tree.sync_and_arrange(
            area,
            10,
            10,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            cursor,
            &cfg,
        );
        assert_eq!(rect_for(&r1, 1), area);

        // 2 -> opens while 1 is focused: splits horizontally (1900 >= 1060) with ratio=0.6.
        // w1 = floor(1900 * 0.6) - 5 = 1140 - 5 = 1135; x2 = 10 + 1135 + 10 = 1155, w2 = 755.
        let g1 = rect_for(&r1, 1);
        let r2 = tree.sync_and_arrange(
            area,
            10,
            10,
            &[(2, Rectangle::default()), (1, g1)],
            Some(2),
            Some(1),
            cursor,
            &cfg,
        );
        assert_eq!(
            rect_for(&r2, 1),
            Rectangle::new((10, 10).into(), (1135, 1060).into())
        );
        assert_eq!(
            rect_for(&r2, 2),
            Rectangle::new((1155, 10).into(), (755, 1060).into())
        );

        // 3 -> opens while 2 is focused (755x1060: height > width -> vertical split, top/bottom 0.6).
        // h2 = floor(1060 * 0.6) - 5 = 636 - 5 = 631; y3 = 10 + 631 + 10 = 651, h3 = 419.
        let g1 = rect_for(&r2, 1);
        let g2 = rect_for(&r2, 2);
        let r3 = tree.sync_and_arrange(
            area,
            10,
            10,
            &[(3, Rectangle::default()), (2, g2), (1, g1)],
            Some(3),
            Some(2),
            cursor,
            &cfg,
        );
        assert_eq!(
            rect_for(&r3, 1),
            Rectangle::new((10, 10).into(), (1135, 1060).into())
        );
        assert_eq!(
            rect_for(&r3, 2),
            Rectangle::new((1155, 10).into(), (755, 631).into())
        );
        assert_eq!(
            rect_for(&r3, 3),
            Rectangle::new((1155, 651).into(), (755, 419).into())
        );

        // Close 3 -> 2 returns to full right half.
        let r_after = tree.sync_and_arrange(
            area,
            10,
            10,
            &[(2, rect_for(&r3, 2)), (1, rect_for(&r3, 1))],
            Some(2),
            Some(3),
            cursor,
            &cfg,
        );
        assert_eq!(
            rect_for(&r_after, 2),
            Rectangle::new((1155, 10).into(), (755, 1060).into())
        );
    }

    #[test]
    fn hsplit_and_vsplit_modes_and_smart_split_choose_sides_by_config_and_cursor() {
        let cfg_before = LayoutConfig {
            dwindle_horizontal_split: 2,
            dwindle_vertical_split: 2,
            ..LayoutConfig::default()
        };
        let mut t1 = DwindleTree::new();
        let area = area_1080p();
        let r1 = t1.sync_and_arrange(
            area,
            10,
            10,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            Point::default(),
            &cfg_before,
        );
        let g1 = rect_for(&r1, 1);
        let r2 = t1.sync_and_arrange(
            area,
            10,
            10,
            &[(2, Rectangle::default()), (1, g1)],
            Some(2),
            Some(1),
            Point::default(),
            &cfg_before,
        );
        // horizontal_split=2 inserts the new window BEFORE (left of) the focused window.
        assert!(rect_for(&r2, 2).loc.x < rect_for(&r2, 1).loc.x);

        // smart_split uses normalized cursor distance from focused center and locks split direction.
        let cfg_smart = LayoutConfig {
            dwindle_smart_split: true,
            ..LayoutConfig::default()
        };
        let mut t_smart = DwindleTree::new();
        let r1 = t_smart.sync_and_arrange(
            area,
            10,
            10,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            Point::default(),
            &cfg_smart,
        );
        let g1 = rect_for(&r1, 1);
        // Put pointer near the TOP edge of window 1 -> ny is strongly negative (|ny| > |nx|)
        // so smart_split forces a vertical locked split with window 2 on top.
        let r2 = t_smart.sync_and_arrange(
            area,
            10,
            10,
            &[(2, Rectangle::default()), (1, g1)],
            Some(2),
            Some(1),
            Point::from((960.0, 40.0)),
            &cfg_smart,
        );
        let (split_h, locked, _) = t_smart.root_split_info().unwrap();
        assert!(!split_h && locked);
        assert!(rect_for(&r2, 2).loc.y < rect_for(&r2, 1).loc.y);
        assert_eq!(rect_for(&r2, 2).loc.x, rect_for(&r2, 1).loc.x);
    }

    #[test]
    fn preserve_split_and_manual_split_keep_ratios_across_open_and_close() {
        let area = Rectangle::new((0, 0).into(), (1200, 900).into());

        // preserve_split=true keeps locked/existing split orientation on sibling promotion.
        let cfg_preserve = LayoutConfig {
            dwindle_preserve_split: true,
            dwindle_smart_split: false,
            ..LayoutConfig::default()
        };
        let mut tree = DwindleTree::new();
        let _ = tree.sync_and_arrange(
            area,
            0,
            0,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            Point::default(),
            &cfg_preserve,
        );
        let r2 = tree.sync_and_arrange(
            area,
            0,
            0,
            &[(2, Rectangle::default()), (1, area)],
            Some(2),
            Some(1),
            Point::default(),
            &cfg_preserve,
        );
        // Split 2 vertically -> subtree (2 / 3) sits inside narrow right half (600 < 900 -> split_h=false).
        let _ = tree.sync_and_arrange(
            area,
            0,
            0,
            &[
                (3, Rectangle::default()),
                (2, rect_for(&r2, 2)),
                (1, rect_for(&r2, 1)),
            ],
            Some(3),
            Some(2),
            Point::default(),
            &cfg_preserve,
        );
        // Remove 1 -> subtree (2 / 3) promotes to root 1200x900; preserve_split keeps split_h=false!
        let r_after = tree.sync_and_arrange(
            area,
            0,
            0,
            &[
                (3, Rectangle::new((600, 450).into(), (600, 450).into())),
                (2, Rectangle::new((600, 0).into(), (600, 450).into())),
            ],
            Some(2),
            None,
            Point::default(),
            &cfg_preserve,
        );
        assert_eq!(rect_for(&r_after, 2).loc.x, rect_for(&r_after, 3).loc.x);
        assert!(rect_for(&r_after, 2).loc.y < rect_for(&r_after, 3).loc.y);

        // manual_split=true splits the same-direction block into equal 1/N strips and rolls back cleanly.
        let cfg_manual = LayoutConfig {
            dwindle_manual_split: true,
            ..LayoutConfig::default()
        };
        let mut manual = DwindleTree::new();
        let m1 = manual.sync_and_arrange(
            area,
            0,
            0,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            Point::default(),
            &cfg_manual,
        );
        let m2 = manual.sync_and_arrange(
            area,
            0,
            0,
            &[(2, Rectangle::default()), (1, rect_for(&m1, 1))],
            Some(2),
            Some(1),
            Point::default(),
            &cfg_manual,
        );
        let m3 = manual.sync_and_arrange(
            area,
            0,
            0,
            &[
                (3, Rectangle::default()),
                (2, rect_for(&m2, 2)),
                (1, rect_for(&m2, 1)),
            ],
            Some(3),
            Some(2),
            Point::default(),
            &cfg_manual,
        );
        assert_eq!(rect_for(&m3, 1).size.w, 400);
        assert_eq!(rect_for(&m3, 2).size.w, 400);
        assert_eq!(rect_for(&m3, 3).size.w, 400);

        // Close middle node 2 -> 1 and 3 expand back to 600px each.
        let m_rem = manual.sync_and_arrange(
            area,
            0,
            0,
            &[(3, rect_for(&m3, 3)), (1, rect_for(&m3, 1))],
            Some(3),
            None,
            Point::default(),
            &cfg_manual,
        );
        assert_eq!(rect_for(&m_rem, 1).size.w, 600);
        assert_eq!(rect_for(&m_rem, 3).size.w, 600);
    }

    #[test]
    fn resize_step_drag_toggle_and_focus_block_behave_like_upstream() {
        let cfg = LayoutConfig::default();
        let area = Rectangle::new((0, 0).into(), (1000, 800).into());
        let mut tree = DwindleTree::new();
        let r1 = tree.sync_and_arrange(
            area,
            0,
            0,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            Point::default(),
            &cfg,
        );
        let r2 = tree.sync_and_arrange(
            area,
            0,
            0,
            &[(2, Rectangle::default()), (1, rect_for(&r1, 1))],
            Some(2),
            Some(1),
            Point::default(),
            &cfg,
        );
        let r3 = tree.sync_and_arrange(
            area,
            0,
            0,
            &[
                (3, Rectangle::default()),
                (2, rect_for(&r2, 2)),
                (1, rect_for(&r2, 1)),
            ],
            Some(3),
            Some(2),
            Point::default(),
            &cfg,
        );
        assert_eq!(rect_for(&r3, 1).size.w, 500);
        assert_eq!(rect_for(&r3, 2).size.h, 400);

        // Focus block from window 1 toward sibling subtree containing (2, 3) returns [2, 3].
        assert_eq!(tree.focus_block_clients(2, 1), Some(vec![2, 3]));
        assert_eq!(tree.focus_block_clients(1, 2), None);

        // Step resize on window 2 adjusts nearest H split (+100px) and V split (-80px).
        assert!(tree.resize_step(2, 100, -80));
        let resized = tree.assign(area, 0, 0);
        assert_eq!(rect_for(&resized, 1).size.w, 600);
        assert_eq!(rect_for(&resized, 2).size.w, 400);
        assert_eq!(rect_for(&resized, 2).size.h, 320);
        assert_eq!(rect_for(&resized, 3).size.h, 480);

        // Toggle current split flips parent of (2, 3) from vertical to horizontal.
        assert!(tree.toggle_current_split(2));
        let flipped = tree.assign(area, 0, 0);
        assert_eq!(rect_for(&flipped, 2).size.h, 800);
        assert_eq!(rect_for(&flipped, 3).size.h, 800);
        assert!(rect_for(&flipped, 2).loc.x < rect_for(&flipped, 3).loc.x);

        // Split direction preference toggles cleanly on leaf.
        assert_eq!(tree.leaf_custom_split_h(1), Some(true));
        assert!(tree.set_split_direction(1, SplitDirectionMode::Toggle));
        assert_eq!(tree.leaf_custom_split_h(1), Some(false));
    }
}
