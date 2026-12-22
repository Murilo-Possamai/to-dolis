
use crate::data::Data;

pub const NODE_H: f32 = 40.0;
pub const ROOT_H: f32 = 52.0;
const V_GAP: f32 = 14.0;
const H_GAP: f32 = 64.0;
const CHAR_W: f32 = 7.8;
const ROOT_CHAR_W: f32 = 12.5;
const MIN_W: f32 = 110.0;
const MAX_W: f32 = 300.0;
const PAD_W: f32 = 64.0;
pub const MAX_LINES: usize = 3;
const LINE_H: f32 = 17.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub id: u64,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub children: usize,
    pub collapsed: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edge {
    pub from: u64,
    pub to: u64,
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
}

#[derive(Debug, Default)]
pub struct Layout {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

impl Layout {
    pub fn bounds(&self) -> (f32, f32, f32, f32) {
        let min_x = self.nodes.iter().map(|n| n.x).fold(f32::MAX, f32::min);
        let min_y = self.nodes.iter().map(|n| n.y).fold(f32::MAX, f32::min);
        let max_x = self.nodes.iter().map(|n| n.x + n.w).fold(f32::MIN, f32::max);
        let max_y = self.nodes.iter().map(|n| n.y + n.h).fold(f32::MIN, f32::max);
        if self.nodes.is_empty() { (0.0, 0.0, 0.0, 0.0) } else { (min_x, min_y, max_x - min_x, max_y - min_y) }
    }
    pub fn node_at(&self, x: f32, y: f32) -> Option<u64> {
        self.nodes.iter().rev().find(|n| x >= n.x && x <= n.x + n.w && y >= n.y && y <= n.y + n.h).map(|n| n.id)
    }
}

pub fn node_width(title: &str, root: bool) -> f32 {
    let chars = title.chars().count() as f32;
    if root {
        (chars * ROOT_CHAR_W + 48.0).clamp(140.0, 420.0)
    } else {
        (chars * CHAR_W + PAD_W).clamp(MIN_W, MAX_W)
    }
}
pub fn title_lines(title: &str) -> usize {
    let cap = ((MAX_W - PAD_W) / CHAR_W).floor() as usize;
    let mut lines = 1;
    let mut used = 0;
    for word in title.split_whitespace() {
        let len = word.chars().count();
        let need = if used == 0 { len } else { used + 1 + len };
        if need <= cap {
            used = need;
        } else if used == 0 {
            lines += (len - 1) / cap;
            used = (len - 1) % cap + 1;
        } else {
            lines += 1 + len.saturating_sub(1) / cap;
            used = (len - 1) % cap + 1;
        }
    }
    lines.min(MAX_LINES)
}

pub fn node_height(title: &str) -> f32 {
    NODE_H + (title_lines(title) - 1) as f32 * LINE_H
}

pub fn layout(data: &Data, project: &str) -> Layout {
    let roots: Vec<usize> = (0..data.tasks.len())
        .filter(|&i| {
            let t = &data.tasks[i];
            t.project == project && data.parent_of(t).is_none() && !data.is_hidden(t)
        })
        .collect();

    let mut out = Layout::default();
    let root_w = node_width(project, true);
    let total = stack_height(data, &roots, 0);
    let root_y = total / 2.0 - ROOT_H / 2.0;
    out.nodes.push(Node { id: 0, x: 0.0, y: root_y, w: root_w, h: ROOT_H, children: roots.len(), collapsed: false });
    let mut top = 0.0;
    for &i in &roots {
        let h = subtree_height(data, i, 0);
        let child = place(data, i, root_w + H_GAP, top, (0.0, 0.0), 0, &mut out);
        out.edges.push(edge((0, data.tasks[i].id), (0.0, root_y, root_w, ROOT_H), child));
        top += h + V_GAP;
    }
    out
}
fn stack_height(data: &Data, items: &[usize], depth: usize) -> f32 {
    if items.is_empty() {
        return 0.0;
    }
    items.iter().map(|&i| subtree_height(data, i, depth)).sum::<f32>() + V_GAP * (items.len() - 1) as f32
}

fn subtree_height(data: &Data, i: usize, depth: usize) -> f32 {
    let t = &data.tasks[i];
    let own = node_height(&t.title);
    if t.collapsed || depth > data.tasks.len() {
        return own;
    }
    stack_height(data, &data.children(t.id), depth + 1).max(own)
}
fn place(data: &Data, i: usize, x: f32, top: f32, inherited: (f32, f32), depth: usize, out: &mut Layout) -> (f32, f32, f32, f32) {
    let t = &data.tasks[i];
    let h = subtree_height(data, i, depth);
    let own = t.offset.unwrap_or([0.0, 0.0]);
    let off = (inherited.0 + own[0], inherited.1 + own[1]);
    let (w, nh) = (node_width(&t.title, false), node_height(&t.title));
    let (nx, ny) = (x + off.0, top + h / 2.0 - nh / 2.0 + off.1);
    let children = data.children(t.id);
    out.nodes.push(Node { id: t.id, x: nx, y: ny, w, h: nh, children: children.len(), collapsed: t.collapsed });
    if !t.collapsed && depth <= data.tasks.len() {
        let mut ctop = top + (h - stack_height(data, &children, depth + 1)) / 2.0;
        for c in children {
            let ch = subtree_height(data, c, depth + 1);
            let child = place(data, c, x + w + H_GAP, ctop, off, depth + 1, out);
            out.edges.push(edge((t.id, data.tasks[c].id), (nx, ny, w, nh), child));
            ctop += ch + V_GAP;
        }
    }
    (nx, ny, w, nh)
}
fn edge(ids: (u64, u64), from: (f32, f32, f32, f32), to: (f32, f32, f32, f32)) -> Edge {
    Edge { from: ids.0, to: ids.1, x1: from.0 + from.2, y1: from.1 + from.3 / 2.0, x2: to.0, y2: to.1 + to.3 / 2.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::Stored;

    fn data() -> (Data, u64, u64, u64) {
        let mut d = Data::default();
        d.add_project("P");
        let a = d.push_task(Stored { title: "a".into(), project: "P".into(), ..Default::default() });
        let b = d.push_task(Stored { title: "b".into(), project: "P".into(), ..Default::default() });
        let a1 = d.add_child(a, "a1").unwrap();
        d.push_task(Stored { title: "fora".into(), project: "Q".into(), ..Default::default() });
        (d, a, b, a1)
    }

    fn node(l: &Layout, id: u64) -> &Node {
        l.nodes.iter().find(|n| n.id == id).unwrap()
    }

    #[test]
    fn tree_goes_right_without_overlaps() {
        let (d, a, b, a1) = data();
        let l = layout(&d, "P");
        assert_eq!(l.nodes.len(), 4);
        assert_eq!(l.edges.len(), 3);
        let (root, na, nb, na1) = (node(&l, 0), node(&l, a), node(&l, b), node(&l, a1));
        assert!(na.x > root.x + root.w && na1.x > na.x + na.w);
        assert_eq!(na.x, nb.x);
        assert!(nb.y >= na.y + NODE_H, "irmãs empilhadas sem sobrepor");
        let e = l.edges.iter().find(|e| e.x2 == na1.x).unwrap();
        assert_eq!((e.x1, e.y1), (na.x + na.w, na.y + NODE_H / 2.0));
        assert_eq!(l.node_at(na1.x + 1.0, na1.y + 1.0), Some(a1));
        assert_eq!(l.node_at(-50.0, -50.0), None);
    }

    #[test]
    fn offset_moves_subtree_and_collapse_hides_children() {
        let (mut d, a, _, a1) = data();
        let before = node(&layout(&d, "P"), a1).clone();
        let ai = d.task_index(a).unwrap();
        d.tasks[ai].offset = Some([30.0, -20.0]);
        let after = layout(&d, "P");
        assert_eq!((node(&after, a1).x, node(&after, a1).y), (before.x + 30.0, before.y - 20.0));

        d.tasks[ai].collapsed = true;
        let l = layout(&d, "P");
        assert!(l.nodes.iter().all(|n| n.id != a1));
        assert_eq!((node(&l, a).children, node(&l, a).collapsed), (1, true));
    }

    #[test]
    fn long_titles_wrap_up_to_three_lines() {
        assert_eq!(title_lines("curto"), 1);
        let cap = ((MAX_W - PAD_W) / CHAR_W).floor() as usize;
        let two = format!("{} {}", "a".repeat(cap - 2), "b".repeat(5));
        assert_eq!(title_lines(&two), 2);
        assert_eq!(title_lines(&"palavra ".repeat(100)), MAX_LINES);
        assert_eq!(title_lines(&"x".repeat(cap * 2 + 1)), 3);
        assert!(node_height(&two) > NODE_H);
        let mut d = Data::default();
        d.add_project("P");
        let a = d.push_task(Stored { title: "palavra ".repeat(100), project: "P".into(), ..Default::default() });
        let b = d.push_task(Stored { title: "b".into(), project: "P".into(), ..Default::default() });
        let l = layout(&d, "P");
        let (na, nb) = (node(&l, a), node(&l, b));
        assert!(nb.y >= na.y + na.h);
    }

    #[test]
    fn widths_follow_title() {
        assert_eq!(node_width("", false), MIN_W);
        assert!(node_width("uma tarefa com título bem comprido", false) > MIN_W);
        assert_eq!(node_width(&"x".repeat(200), false), MAX_W);
    }
}
