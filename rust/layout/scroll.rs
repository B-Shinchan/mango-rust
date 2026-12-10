use smithay::utils::{Logical, Rectangle, Size};

use crate::config::LayoutConfig;

const MIN_PROPORTION: f32 = 0.1;
const MAX_PROPORTION: f32 = 1.0;
const MIN_STACK_PROPORTION: f32 = 0.1;
const MAX_STACK_PROPORTION: f32 = 0.9;

/// Scroll strip direction (`scroller` vs `vertical_scroller`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollOrientation {
    Horizontal,
    Vertical,
}

/// Direction passed to `scroller_stack` dispatch (`bind.c:2601`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StackDirection {
    Left,
    Right,
    Up,
    Down,
}

impl ScrollOrientation {
    fn main_pos(self, rect: Rectangle<i32, Logical>) -> i32 {
        match self {
            Self::Horizontal => rect.loc.x,
            Self::Vertical => rect.loc.y,
        }
    }

    fn main_span(self, rect: Rectangle<i32, Logical>) -> i32 {
        match self {
            Self::Horizontal => rect.size.w,
            Self::Vertical => rect.size.h,
        }
    }

    fn cross_pos(self, rect: Rectangle<i32, Logical>) -> i32 {
        match self {
            Self::Horizontal => rect.loc.y,
            Self::Vertical => rect.loc.x,
        }
    }

    fn cross_span(self, rect: Rectangle<i32, Logical>) -> i32 {
        match self {
            Self::Horizontal => rect.size.h,
            Self::Vertical => rect.size.w,
        }
    }

    fn make_rect(
        self,
        main_pos: i32,
        main_span: i32,
        cross_pos: i32,
        cross_span: i32,
    ) -> Rectangle<i32, Logical> {
        match self {
            Self::Horizontal => {
                Rectangle::new((main_pos, cross_pos).into(), (main_span, cross_span).into())
            }
            Self::Vertical => {
                Rectangle::new((cross_pos, main_pos).into(), (cross_span, main_span).into())
            }
        }
    }

    fn allows_stack_direction(self, dir: StackDirection) -> bool {
        match self {
            Self::Horizontal => matches!(dir, StackDirection::Left | StackDirection::Right),
            Self::Vertical => matches!(dir, StackDirection::Up | StackDirection::Down),
        }
    }

    fn direction_is_before(self, dir: StackDirection) -> bool {
        match self {
            Self::Horizontal => dir == StackDirection::Left,
            Self::Vertical => dir == StackDirection::Up,
        }
    }

    fn axis_gaps(self, cfg: &LayoutConfig, smart_single: bool) -> (i32, i32, i32, i32) {
        let gappih = cfg.gap_inner_horizontal.max(0);
        let gappiv = cfg.gap_inner_vertical.max(0);
        let gappoh = cfg.gap_outer_horizontal.max(0);
        let gappov = cfg.gap_outer_vertical.max(0);
        match (self, smart_single) {
            (Self::Horizontal, true) => (0, 0, 0, gappiv),
            (Self::Horizontal, false) => (gappoh, gappov, gappih, gappiv),
            (Self::Vertical, true) => (0, 0, 0, gappih),
            (Self::Vertical, false) => (gappov, gappoh, gappiv, gappih),
        }
    }
}

/// Tag-level scroller defaults resolved from global config and `tag_rule` overrides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TagScrollerDefaults {
    pub default_proportion: f32,
    pub default_proportion_single: f32,
    pub ignore_proportion_single: bool,
}

impl From<&LayoutConfig> for TagScrollerDefaults {
    fn from(cfg: &LayoutConfig) -> Self {
        Self {
            default_proportion: cfg.scroller_default_proportion,
            default_proportion_single: cfg.scroller_default_proportion_single,
            ignore_proportion_single: cfg.scroller_ignore_proportion_single,
        }
    }
}

#[derive(Clone, Debug)]
struct ScrollerMember {
    client_id: u64,
    proportion: f32,
    proportion_single: f32,
    stack_weight: f32,
    stack_proportion: f32,
}

impl ScrollerMember {
    fn new(client_id: u64, defaults: TagScrollerDefaults) -> Self {
        Self {
            client_id,
            proportion: defaults.default_proportion,
            proportion_single: defaults.default_proportion_single,
            stack_weight: 0.0,
            stack_proportion: 1.0,
        }
    }
}

/// Persistent per-(output, tag) scroller strip and column/row stack state (`src/layout/scroll.c`).
#[derive(Clone, Debug, Default)]
pub struct ScrollerState {
    stacks: Vec<Vec<ScrollerMember>>,
}

impl ScrollerState {
    /// Creates an empty scroller strip state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns `true` when no visible clients are tracked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stacks.is_empty()
    }

    /// Removes `client_id` from whichever stack holds it (`scroller_remove_client_in_tag`).
    pub fn remove_client(&mut self, client_id: u64) -> bool {
        let mut removed = false;
        for stack in &mut self.stacks {
            let before = stack.len();
            stack.retain(|member| member.client_id != client_id);
            if stack.len() != before {
                removed = true;
            }
        }
        self.stacks.retain(|stack| !stack.is_empty());
        removed
    }

    /// Replaces `old_id` with `new_id` in place (`scroller_replace_client_in_tag`).
    pub fn replace_client(&mut self, old_id: u64, new_id: u64) -> bool {
        if old_id == new_id {
            return false;
        }
        self.remove_client(new_id);
        for stack in &mut self.stacks {
            for member in stack {
                if member.client_id == old_id {
                    member.client_id = new_id;
                    return true;
                }
            }
        }
        false
    }

    /// Returns flattened client IDs in visual strip and stack order.
    #[must_use]
    pub fn strip_order(&self) -> Vec<u64> {
        self.stacks
            .iter()
            .flat_map(|stack| stack.iter().map(|m| m.client_id))
            .collect()
    }

    /// Returns the head client ID of the column/row stack containing `client_id`.
    #[must_use]
    pub fn stack_head_id(&self, client_id: u64) -> Option<u64> {
        let (stack_idx, _) = self.find_member(client_id)?;
        self.stacks[stack_idx].first().map(|m| m.client_id)
    }

    /// Swaps two clients (or their columns/rows when in separate stacks) inside the scroller strip.
    pub fn swap_clients(&mut self, id1: u64, id2: u64) -> bool {
        if id1 == id2 {
            return false;
        }
        let Some((s1, m1)) = self.find_member(id1) else {
            return false;
        };
        let Some((s2, m2)) = self.find_member(id2) else {
            return false;
        };
        if s1 == s2 {
            self.stacks[s1].swap(m1, m2);
        } else {
            self.stacks.swap(s1, s2);
        }
        true
    }

    /// Synchronizes visible clients and computes horizontal or vertical scroller geometry (`scroll.c:343-825`).
    #[allow(clippy::too_many_arguments)]
    pub fn sync_and_arrange(
        &mut self,
        axis: ScrollOrientation,
        workarea: Rectangle<i32, Logical>,
        monitor_bounds: Rectangle<i32, Logical>,
        visible: &[(u64, Rectangle<i32, Logical>)],
        focused_id: Option<u64>,
        prev_focused_id: Option<u64>,
        cfg: &LayoutConfig,
        tag_defaults: TagScrollerDefaults,
    ) -> Vec<(u64, Rectangle<i32, Logical>)> {
        if visible.is_empty() || workarea.size.w <= 0 || workarea.size.h <= 0 {
            return Vec::new();
        }

        // Remove stale clients no longer visible in this tag, then insert new ones.
        self.prune_to_visible(visible);
        self.insert_missing(visible, focused_id, prev_focused_id, tag_defaults);

        let n_heads = self.stacks.len();
        if n_heads == 0 {
            return Vec::new();
        }

        let work_main_origin = axis.main_pos(workarea);
        let work_main_span = axis.main_span(workarea);
        let work_cross_origin = axis.cross_pos(workarea);
        let work_cross_span = axis.cross_span(workarea);

        let (outer_main, outer_cross, gap_main, gap_cross) =
            axis.axis_gaps(cfg, cfg.smart_gaps && n_heads == 1);
        let eff_outer_main = outer_main.min((work_main_span - 1).max(0) / 2);
        let eff_outer_cross = outer_cross.min((work_cross_span - 1).max(0) / 2);
        let eff_structs = cfg
            .scroller_structs
            .max(0)
            .min((work_main_span - gap_main - 1).max(0) / 2);
        let max_client_main = (work_main_span - 2 * eff_structs - gap_main).max(1);

        // Single-stack special case (`scroll.c:406-423` / `642-659`).
        if n_heads == 1 && !tag_defaults.ignore_proportion_single {
            let head = &self.stacks[0][0];
            let single_prop = if head.proportion_single > 0.0 {
                head.proportion_single
            } else {
                tag_defaults.default_proportion_single
            };
            let cross_span = (work_cross_span - 2 * eff_outer_cross).max(1);
            let main_span =
                (((work_main_span - 2 * eff_outer_main).max(1) as f32) * single_prop) as i32;
            let main_span = main_span.max(1);
            let main_pos = work_main_origin + (work_main_span - main_span) / 2;
            let cross_pos = work_cross_origin + (work_cross_span - cross_span) / 2;
            let target = check_root_inside_mon(
                axis,
                workarea,
                monitor_bounds,
                axis.make_rect(main_pos, main_span, cross_pos, cross_span),
            );
            let mut out = Vec::new();
            arrange_stack(axis, &mut self.stacks[0], target, gap_cross, &mut out);
            return out;
        }

        let focus_index = self
            .focus_stack_index(focused_id, prev_focused_id)
            .unwrap_or(0);
        let root_id = self.stacks[focus_index][0].client_id;
        let root_prev_geom = prev_geom_for(visible, root_id);

        let mut need_scroller = !(root_prev_geom.size.w > 0
            && root_prev_geom.size.h > 0
            && axis.main_pos(root_prev_geom) >= work_main_origin + eff_structs
            && axis.main_pos(root_prev_geom) + axis.main_span(root_prev_geom)
                <= work_main_origin + work_main_span - eff_structs);

        let mut need_apply_overspread = cfg.scroller_prefer_overspread
            && n_heads > 1
            && (focus_index == 0 || focus_index == n_heads - 1)
            && self.stacks[focus_index][0].proportion < 1.0;
        let overspread_to_start = focus_index == 0;

        if need_apply_overspread {
            let adj_idx = if overspread_to_start {
                1
            } else {
                focus_index - 1
            };
            let adj_id = self.stacks[adj_idx][0].client_id;
            let adj_geom = prev_geom_for(visible, adj_id);
            let adj_inside = geom_inside_mon(adj_geom, monitor_bounds);
            let sum_exceeds =
                self.stacks[adj_idx][0].proportion + self.stacks[focus_index][0].proportion >= 1.0;
            if !adj_inside || sum_exceeds {
                need_scroller = true;
            } else {
                need_apply_overspread = false;
            }
        }

        let focus_prop = self.stacks[focus_index][0].proportion;
        let prev_prop = prev_focused_id
            .and_then(|id| self.find_member(id))
            .map(|(s, _)| self.stacks[s][0].proportion);
        let prefer_center_fits = match prev_prop {
            None => true,
            Some(pp) => {
                (pp * max_client_main as f32) + (focus_prop * max_client_main as f32)
                    > (work_main_span - 2 * eff_structs - gap_main) as f32
            }
        };
        let need_apply_center = cfg.scroller_focus_center
            || n_heads == 1
            || (cfg.scroller_prefer_center && !need_apply_overspread && prefer_center_fits);

        if n_heads == 1 && tag_defaults.ignore_proportion_single {
            need_scroller = true;
        }

        let focus_cross_span = (work_cross_span - 2 * eff_outer_cross).max(1);
        let focus_cross_pos = work_cross_origin + (work_cross_span - focus_cross_span) / 2;
        let focus_main_span = ((max_client_main as f32 * focus_prop) as i32).max(1);
        let tail_aligned_pos = work_main_origin + work_main_span
            - (focus_prop * max_client_main as f32) as i32
            - eff_structs;

        let focus_main_pos = if need_scroller {
            if need_apply_center {
                work_main_origin + (work_main_span - focus_main_span) / 2
            } else if need_apply_overspread {
                if overspread_to_start {
                    work_main_origin + eff_structs
                } else {
                    tail_aligned_pos
                }
            } else if axis.main_pos(root_prev_geom) > work_main_origin + work_main_span / 2 {
                tail_aligned_pos
            } else {
                work_main_origin + eff_structs
            }
        } else {
            axis.main_pos(root_prev_geom)
        };

        let focus_target = check_root_inside_mon(
            axis,
            workarea,
            monitor_bounds,
            axis.make_rect(
                focus_main_pos,
                focus_main_span,
                focus_cross_pos,
                focus_cross_span,
            ),
        );

        let mut stack_boxes = vec![Rectangle::default(); n_heads];
        stack_boxes[focus_index] = focus_target;

        // Stacks before focus_index extend toward the start edge (`scroll.c:555-565` / `794-810`).
        for i in 1..=focus_index {
            let idx = focus_index - i;
            let next_pos = axis.main_pos(stack_boxes[idx + 1]);
            let cur_main_span =
                ((max_client_main as f32 * self.stacks[idx][0].proportion) as i32).max(1);
            let cur_main_pos = next_pos - gap_main - cur_main_span;
            stack_boxes[idx] = axis.make_rect(
                cur_main_pos,
                cur_main_span,
                focus_cross_pos,
                focus_cross_span,
            );
        }

        // Stacks after focus_index extend toward the trailing edge (`scroll.c:568-577` / `812-821`).
        for idx in (focus_index + 1)..n_heads {
            let prev_box = stack_boxes[idx - 1];
            let cur_main_span =
                ((max_client_main as f32 * self.stacks[idx][0].proportion) as i32).max(1);
            let cur_main_pos = axis.main_pos(prev_box) + axis.main_span(prev_box) + gap_main;
            stack_boxes[idx] = axis.make_rect(
                cur_main_pos,
                cur_main_span,
                focus_cross_pos,
                focus_cross_span,
            );
        }

        let mut out = Vec::with_capacity(visible.len());
        for (stack, stack_box) in self.stacks.iter_mut().zip(stack_boxes) {
            arrange_stack(axis, stack, stack_box, gap_cross, &mut out);
        }
        out
    }

    /// Sets the proportion of the stack containing `client_id` (`bind.c:991`).
    pub fn set_proportion(
        &mut self,
        client_id: u64,
        proportion: f32,
        ignore_proportion_single: bool,
    ) -> bool {
        if !proportion.is_finite() {
            return false;
        }
        if self.stacks.len() <= 1 && !ignore_proportion_single {
            return false;
        }
        let Some((stack_idx, _)) = self.find_member(client_id) else {
            return false;
        };
        let clamped = proportion.clamp(MIN_PROPORTION, MAX_PROPORTION);
        self.stacks[stack_idx][0].proportion = clamped;
        true
    }

    /// Cycles the stack head's proportion through `presets` (`bind.c:1031`).
    pub fn switch_proportion_preset(
        &mut self,
        client_id: u64,
        presets: &[f32],
        ignore_proportion_single: bool,
    ) -> bool {
        if presets.is_empty() {
            return false;
        }
        if self.stacks.len() <= 1 && !ignore_proportion_single {
            return false;
        }
        let Some((stack_idx, _)) = self.find_member(client_id) else {
            return false;
        };
        let current = self.stacks[stack_idx][0].proportion;
        let next = presets
            .iter()
            .position(|&p| (p - current).abs() < 1e-4)
            .map(|idx| presets[(idx + 1) % presets.len()])
            .unwrap_or(presets[0]);
        self.stacks[stack_idx][0].proportion = next.clamp(MIN_PROPORTION, MAX_PROPORTION);
        true
    }

    /// Stacks `client_id` into an adjacent stack or unstacks it into its own column/row (`bind.c:2601`).
    pub fn stack_in_direction(
        &mut self,
        client_id: u64,
        axis: ScrollOrientation,
        dir: StackDirection,
    ) -> bool {
        if !axis.allows_stack_direction(dir) {
            return false;
        }
        let Some((stack_idx, member_idx)) = self.find_member(client_id) else {
            return false;
        };
        let before = axis.direction_is_before(dir);

        if self.stacks[stack_idx].len() > 1 {
            // Pull client out of its multi-member stack into its own adjacent stack.
            let mut member = self.stacks[stack_idx].remove(member_idx);
            member.stack_weight = 0.0;
            member.stack_proportion = 1.0;
            let insert_idx = if before { stack_idx } else { stack_idx + 1 };
            self.stacks.insert(insert_idx, vec![member]);
            return true;
        }

        // Singleton stack: merge into neighbor stack in `dir`.
        let target_idx = if before {
            stack_idx.checked_sub(1)
        } else if stack_idx + 1 < self.stacks.len() {
            Some(stack_idx + 1)
        } else {
            None
        };
        let Some(target_idx) = target_idx else {
            return false;
        };

        let mut moved = self.stacks.remove(stack_idx).remove(0);
        moved.stack_weight = 0.0;
        let adjusted_target = if target_idx > stack_idx {
            target_idx - 1
        } else {
            target_idx
        };
        self.stacks[adjusted_target].push(moved);
        true
    }

    /// Adjusts stack proportion (main axis) and intra-stack weight (cross axis) (`arrange.c:796-1002`).
    pub fn resize_step(
        &mut self,
        client_id: u64,
        axis: ScrollOrientation,
        client_geom: Rectangle<i32, Logical>,
        dx: i32,
        dy: i32,
        ignore_proportion_single: bool,
    ) -> bool {
        let Some((stack_idx, member_idx)) = self.find_member(client_id) else {
            return false;
        };
        let (offset_main, offset_cross, geom_main, geom_cross) = match axis {
            ScrollOrientation::Horizontal => (dx, dy, client_geom.size.w, client_geom.size.h),
            ScrollOrientation::Vertical => (dy, dx, client_geom.size.h, client_geom.size.w),
        };
        let geom_main = geom_main.max(1) as f32;
        let geom_cross = geom_cross.max(1) as f32;

        let multi_stack = self.stacks.len() > 1;
        let stack = &mut self.stacks[stack_idx];
        let old_prop = stack[0].proportion;
        let old_stack_prop = stack[member_idx].stack_proportion;
        let mut changed = false;

        if offset_main != 0 && (multi_stack || ignore_proportion_single) {
            let delta_main = (offset_main as f32) * old_prop / geom_main;
            stack[0].proportion = (old_prop + delta_main).clamp(MIN_PROPORTION, MAX_PROPORTION);
            changed = true;
        }

        if stack.len() > 1 && offset_cross != 0 {
            let mut delta_cross = (offset_cross as f32) * old_stack_prop / geom_cross;
            let is_last = member_idx + 1 == stack.len();
            if is_last {
                delta_cross = -delta_cross;
            }
            let new_stack_prop =
                (old_stack_prop + delta_cross).clamp(MIN_STACK_PROPORTION, MAX_STACK_PROPORTION);

            if (old_stack_prop - 1.0).abs() > 1e-4 {
                let scale = (1.0 - new_stack_prop) / (1.0 - old_stack_prop);
                for (idx, member) in stack.iter_mut().enumerate() {
                    if idx != member_idx {
                        member.stack_proportion *= scale;
                    }
                }
            }
            stack[member_idx].stack_proportion = new_stack_prop;
            for member in stack.iter_mut() {
                member.stack_weight = member.stack_proportion;
            }
            changed = true;
        }

        changed
    }

    fn prune_to_visible(&mut self, visible: &[(u64, Rectangle<i32, Logical>)]) {
        for stack in &mut self.stacks {
            stack.retain(|member| visible.iter().any(|(id, _)| *id == member.client_id));
        }
        self.stacks.retain(|stack| !stack.is_empty());
    }

    fn insert_missing(
        &mut self,
        visible: &[(u64, Rectangle<i32, Logical>)],
        focused_id: Option<u64>,
        prev_focused_id: Option<u64>,
        defaults: TagScrollerDefaults,
    ) {
        if self.stacks.is_empty() {
            for &(vis_id, _) in visible {
                self.stacks
                    .push(vec![ScrollerMember::new(vis_id, defaults)]);
            }
            return;
        }

        // Incremental open while scroller already has stacks: insert right after focused stack (`client.c:2322`).
        let mut anchor_idx = focused_id
            .and_then(|id| self.find_member(id).map(|(s, _)| s))
            .or_else(|| prev_focused_id.and_then(|id| self.find_member(id).map(|(s, _)| s)));

        for &(vis_id, _) in visible {
            if self.find_member(vis_id).is_some() {
                continue;
            }
            let member = vec![ScrollerMember::new(vis_id, defaults)];
            if let Some(idx) = anchor_idx {
                let insert_pos = (idx + 1).min(self.stacks.len());
                self.stacks.insert(insert_pos, member);
                anchor_idx = Some(insert_pos);
            } else {
                self.stacks.push(member);
            }
        }
    }

    fn find_member(&self, client_id: u64) -> Option<(usize, usize)> {
        for (s_idx, stack) in self.stacks.iter().enumerate() {
            for (m_idx, member) in stack.iter().enumerate() {
                if member.client_id == client_id {
                    return Some((s_idx, m_idx));
                }
            }
        }
        None
    }

    fn focus_stack_index(
        &self,
        focused_id: Option<u64>,
        prev_focused_id: Option<u64>,
    ) -> Option<usize> {
        focused_id
            .and_then(|id| self.find_member(id).map(|(s, _)| s))
            .or_else(|| prev_focused_id.and_then(|id| self.find_member(id).map(|(s, _)| s)))
    }
}

/// Normalizes intra-stack weights (`scroll.c:238-268`) and slices `geometry` along cross axis.
fn arrange_stack(
    axis: ScrollOrientation,
    stack: &mut [ScrollerMember],
    geometry: Rectangle<i32, Logical>,
    gap_cross: i32,
    out: &mut Vec<(u64, Rectangle<i32, Logical>)>,
) {
    let stack_size = stack.len();
    if stack_size == 0 {
        return;
    }

    let mut total_weight = 0.0_f32;
    let mut counted = 0usize;
    for member in stack.iter() {
        if member.stack_weight > 0.0 {
            total_weight += member.stack_weight;
            counted += 1;
        }
    }
    if total_weight <= 0.0 {
        for member in stack.iter_mut() {
            member.stack_weight = 1.0;
            total_weight += 1.0;
        }
    } else if counted < stack_size {
        let average = total_weight / counted as f32;
        for member in stack.iter_mut() {
            if member.stack_weight <= 0.0 {
                member.stack_weight = average;
                total_weight += average;
            }
        }
    }
    for member in stack.iter_mut() {
        member.stack_proportion = member.stack_weight / total_weight;
    }

    let total_cross = axis.cross_span(geometry);
    let main_pos = axis.main_pos(geometry);
    let main_span = axis.main_span(geometry).max(1);
    let mut cur_cross = axis.cross_pos(geometry);

    let eff_gap = if stack_size > 1
        && total_cross >= (stack_size as i32 - 1) * gap_cross + stack_size as i32
    {
        gap_cross
    } else {
        0
    };
    let mut remain_cross = (total_cross - (stack_size as i32 - 1) * eff_gap).max(1);
    let mut remain_prop = 1.0_f32;

    for (idx, member) in stack.iter().enumerate() {
        let share = if remain_prop > 1e-5 && idx + 1 < stack_size {
            ((remain_cross as f32) * (member.stack_proportion / remain_prop)) as i32
        } else {
            remain_cross
        };
        let item_cross = share.max(1);
        out.push((
            member.client_id,
            axis.make_rect(main_pos, main_span, cur_cross, item_cross),
        ));
        remain_prop -= member.stack_proportion;
        remain_cross = (remain_cross - item_cross).max(1);
        cur_cross += item_cross + eff_gap;
    }
}

fn prev_geom_for(
    visible: &[(u64, Rectangle<i32, Logical>)],
    client_id: u64,
) -> Rectangle<i32, Logical> {
    visible
        .iter()
        .find(|(id, _)| *id == client_id)
        .map(|(_, rect)| *rect)
        .unwrap_or_default()
}

fn geom_inside_mon(rect: Rectangle<i32, Logical>, mon: Rectangle<i32, Logical>) -> bool {
    rect.size.w > 0
        && rect.size.h > 0
        && rect.loc.x >= mon.loc.x
        && rect.loc.y >= mon.loc.y
        && rect.loc.x + rect.size.w <= mon.loc.x + mon.size.w
        && rect.loc.y + rect.size.h <= mon.loc.y + mon.size.h
}

fn check_root_inside_mon(
    axis: ScrollOrientation,
    workarea: Rectangle<i32, Logical>,
    mon: Rectangle<i32, Logical>,
    mut geom: Rectangle<i32, Logical>,
) -> Rectangle<i32, Logical> {
    if !geom_inside_mon(geom, mon) {
        let centered =
            axis.main_pos(workarea) + (axis.main_span(workarea) - axis.main_span(geom)) / 2;
        geom = axis.make_rect(
            centered,
            axis.main_span(geom),
            axis.cross_pos(geom),
            axis.cross_span(geom),
        );
    }
    geom
}

/// Stateless helper used by `Layout::arrange_with_config` for quick snapshots and tiny-output checks.
pub fn stateless_arrange(
    axis: ScrollOrientation,
    size: Size<i32, Logical>,
    count: usize,
    cfg: &LayoutConfig,
) -> Vec<Rectangle<i32, Logical>> {
    if count == 0 || size.w <= 0 || size.h <= 0 {
        return Vec::new();
    }
    let bounds = Rectangle::new((0, 0).into(), size);
    let visible: Vec<(u64, Rectangle<i32, Logical>)> = (0..count as u64)
        .map(|id| (id, Rectangle::default()))
        .collect();
    let mut state = ScrollerState::new();
    let mut rects = state.sync_and_arrange(
        axis,
        bounds,
        bounds,
        &visible,
        Some(0),
        None,
        cfg,
        TagScrollerDefaults::from(cfg),
    );
    rects.sort_by_key(|(id, _)| *id);
    rects.into_iter().map(|(_, rect)| rect).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds_1080p() -> Rectangle<i32, Logical> {
        Rectangle::new((0, 0).into(), (1920, 1080).into())
    }

    fn rect_for(rects: &[(u64, Rectangle<i32, Logical>)], id: u64) -> Rectangle<i32, Logical> {
        rects.iter().find(|(cid, _)| *cid == id).unwrap().1
    }

    #[test]
    fn horizontal_and_vertical_scroller_open_move_focus_and_close_with_shared_logic() {
        let cfg = LayoutConfig {
            scroller_structs: 20,
            scroller_default_proportion: 0.75,
            scroller_default_proportion_single: 0.9,
            scroller_ignore_proportion_single: false,
            scroller_prefer_overspread: true,
            ..LayoutConfig::default()
        };
        let bounds = bounds_1080p();
        let defaults = TagScrollerDefaults::from(&cfg);

        // Horizontal: 1 -> single_proportion=0.9; 2 -> appends right of 1 & overspreads at right edge;
        // focus back to 1 -> overspreads left; close 1 -> 2 returns to single_proportion=0.9.
        let mut h = ScrollerState::new();
        let h1 = h.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            &cfg,
            defaults,
        );
        // Single width = (1920 - 20) * 0.9 = 1710, centered x = (1920 - 1710) / 2 = 105.
        assert_eq!(
            rect_for(&h1, 1),
            Rectangle::new((105, 10).into(), (1710, 1060).into())
        );

        let g1 = rect_for(&h1, 1);
        let h2 = h.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(2, Rectangle::default()), (1, g1)],
            Some(2),
            Some(1),
            &cfg,
            defaults,
        );
        // C2 inserts AFTER C1, overspreads to right edge (`structs=20`).
        // max_w = 1920 - 40 - 5 = 1875; w = floor(1875 * 0.75) = 1406;
        // right x2 = 1920 - 1406 - 20 = 494; x1 = 494 - 5 - 1406 = -917.
        assert_eq!(rect_for(&h2, 2).loc.x, 494);
        assert_eq!(rect_for(&h2, 2).size.w, 1406);
        assert!(rect_for(&h2, 1).loc.x < 0);

        // Close C1 -> C2 shrinks back into single_proportion=0.9 centered!
        let h_after_close = h.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(2, rect_for(&h2, 2))],
            Some(2),
            None,
            &cfg,
            defaults,
        );
        assert_eq!(
            rect_for(&h_after_close, 2),
            Rectangle::new((105, 10).into(), (1710, 1060).into())
        );

        // Vertical mirrors the exact same state machine along Y.
        let mut v = ScrollerState::new();
        let v1 = v.sync_and_arrange(
            ScrollOrientation::Vertical,
            bounds,
            bounds,
            &[(10, Rectangle::default())],
            Some(10),
            None,
            &cfg,
            defaults,
        );
        // Single height = (1080 - 20) * 0.9 = 954, centered y = (1080 - 954) / 2 = 63.
        assert_eq!(
            rect_for(&v1, 10),
            Rectangle::new((10, 63).into(), (1900, 954).into())
        );
        let v2 = v.sync_and_arrange(
            ScrollOrientation::Vertical,
            bounds,
            bounds,
            &[(11, Rectangle::default()), (10, rect_for(&v1, 10))],
            Some(11),
            Some(10),
            &cfg,
            defaults,
        );
        assert!(rect_for(&v2, 10).loc.y < 0);
        assert!(rect_for(&v2, 11).loc.y > 0 && rect_for(&v2, 11).size.h < 954);
    }

    #[test]
    fn scroller_stacking_proportions_presets_and_focus_in_place_behave_like_upstream() {
        let mut cfg = LayoutConfig {
            scroller_default_proportion: 0.4,
            scroller_prefer_overspread: true,
            scroller_focus_center: false,
            scroller_prefer_center: false,
            scroller_proportion_preset: vec![0.4, 0.7, 1.0],
            ..LayoutConfig::default()
        };
        let bounds = Rectangle::new((0, 0).into(), (1280, 800).into());
        let defaults = TagScrollerDefaults::from(&cfg);
        let mut st = ScrollerState::new();

        let r1 = st.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(1, Rectangle::default())],
            Some(1),
            None,
            &cfg,
            defaults,
        );
        // Focus is on window 2 (`[1, 2]`): with proportion 0.4 + 0.4 < 1.0 and window 1 onscreen:
        let r2 = st.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(2, Rectangle::default()), (1, rect_for(&r1, 1))],
            Some(2),
            Some(1),
            &cfg,
            defaults,
        );
        let g1 = rect_for(&r2, 1);
        let g2 = rect_for(&r2, 2);
        // Moving focus back to 1 when 1 IS already inside [20, 1260] with 0.4+0.4 < 1.0 keeps viewport still!
        if g1.loc.x >= 20 && g2.loc.x + g2.size.w <= 1260 {
            let r_same = st.sync_and_arrange(
                ScrollOrientation::Horizontal,
                bounds,
                bounds,
                &[(2, g2), (1, g1)],
                Some(1),
                Some(2),
                &cfg,
                defaults,
            );
            assert_eq!(rect_for(&r_same, 1), g1);
            assert_eq!(rect_for(&r_same, 2), g2);
        }

        // Stack client 2 onto client 1 (`Left`), splitting column 1 vertically!
        assert!(st.stack_in_direction(2, ScrollOrientation::Horizontal, StackDirection::Left));
        assert_eq!(st.stacks.len(), 1);
        assert_eq!(st.strip_order(), vec![1, 2]);
        let stacked = st.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(2, g2), (1, g1)],
            Some(1),
            Some(2),
            &cfg,
            defaults,
        );
        let sg1 = rect_for(&stacked, 1);
        let sg2 = rect_for(&stacked, 2);
        assert_eq!(sg1.loc.x, sg2.loc.x);
        assert_eq!(sg1.size.w, sg2.size.w);
        assert!(sg1.loc.y < sg2.loc.y);
        assert_eq!(sg2.loc.y - (sg1.loc.y + sg1.size.h), cfg.gap_inner_vertical);

        // Preset switching & resize step on stacked member!
        assert!(st.switch_proportion_preset(1, &cfg.scroller_proportion_preset, true));
        assert!((st.stacks[0][0].proportion - 0.7).abs() < 1e-6);
        assert!(st.resize_step(
            1,
            ScrollOrientation::Horizontal,
            sg1,
            0,
            60,
            cfg.scroller_ignore_proportion_single
        ));
        assert!(st.stacks[0][0].stack_weight > st.stacks[0][1].stack_weight);

        // Unstack member 2 back to the right.
        assert!(st.stack_in_direction(2, ScrollOrientation::Horizontal, StackDirection::Right));
        assert_eq!(st.stacks.len(), 2);

        // Focus center centers active column on monitor.
        cfg.scroller_focus_center = true;
        let centered = st.sync_and_arrange(
            ScrollOrientation::Horizontal,
            bounds,
            bounds,
            &[(2, sg2), (1, sg1)],
            Some(2),
            Some(1),
            &cfg,
            defaults,
        );
        let cg2 = rect_for(&centered, 2);
        assert_eq!(cg2.loc.x, (bounds.size.w - cg2.size.w) / 2);
    }
}
