//! Árbol de divisiones de una pestaña.

use crate::gpu::Rect;

#[derive(Debug)]
pub enum Node {
    Leaf(u64),
    Split { vertical: bool, ratio: f32, a: Box<Node>, b: Box<Node> },
}

/// Divisor entre paneles; `path` identifica su nodo (false = a, true = b).
#[derive(Debug, Clone)]
pub struct Divider {
    pub vertical: bool,
    pub line: Rect,
    pub area: Rect,
    pub path: Vec<bool>,
}

impl Node {
    pub fn layout(&self, r: Rect, gap: f32, panes: &mut Vec<(u64, Rect)>, divs: &mut Vec<Divider>) {
        self.walk(r, gap, panes, divs, &mut Vec::new());
    }

    fn walk(&self, r: Rect, gap: f32, panes: &mut Vec<(u64, Rect)>, divs: &mut Vec<Divider>, path: &mut Vec<bool>) {
        match self {
            Node::Leaf(id) => panes.push((*id, r)),
            Node::Split { vertical, ratio, a, b } => {
                let (ra, line, rb) = if *vertical {
                    let w = ((r.w - gap) * ratio).round();
                    let x = r.x + w;
                    (Rect { w, ..r }, Rect { x, w: gap, ..r }, Rect { x: x + gap, w: r.w - w - gap, ..r })
                } else {
                    let h = ((r.h - gap) * ratio).round();
                    let y = r.y + h;
                    (Rect { h, ..r }, Rect { y, h: gap, ..r }, Rect { y: y + gap, h: r.h - h - gap, ..r })
                };
                divs.push(Divider { vertical: *vertical, line, area: r, path: path.clone() });
                for (side, node, rect) in [(false, a, ra), (true, b, rb)] {
                    path.push(side);
                    node.walk(rect, gap, panes, divs, path);
                    path.pop();
                }
            },
        }
    }

    pub fn split(&mut self, target: u64, new: u64, vertical: bool) {
        match self {
            Node::Leaf(id) if *id == target => {
                let (a, b) = (Box::new(Node::Leaf(target)), Box::new(Node::Leaf(new)));
                *self = Node::Split { vertical, ratio: 0.5, a, b };
            },
            Node::Leaf(_) => {},
            Node::Split { a, b, .. } => {
                a.split(target, new, vertical);
                b.split(target, new, vertical);
            },
        }
    }

    /// Quita un panel; `None` si no queda ninguno.
    pub fn remove(self, id: u64) -> Option<Node> {
        match self {
            Node::Leaf(l) => (l != id).then_some(Node::Leaf(l)),
            Node::Split { vertical, ratio, a, b } => match (a.remove(id), b.remove(id)) {
                (Some(a), Some(b)) => Some(Node::Split { vertical, ratio, a: a.into(), b: b.into() }),
                (a, b) => a.or(b),
            },
        }
    }

    pub fn set_ratio(&mut self, path: &[bool], value: f32) {
        if let Node::Split { ratio, a, b, .. } = self {
            match path {
                [] => *ratio = value.clamp(0.1, 0.9),
                [side, rest @ ..] => if *side { b } else { a }.set_ratio(rest, value),
            }
        }
    }

    pub fn leaves(&self) -> Vec<u64> {
        match self {
            Node::Leaf(id) => vec![*id],
            Node::Split { a, b, .. } => [a.leaves(), b.leaves()].concat(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_layout_remove() {
        let mut n = Node::Leaf(1);
        n.split(1, 2, true);
        n.split(2, 3, false);
        assert_eq!(n.leaves(), [1, 2, 3]);
        n.set_ratio(&[true], 0.25);
        let (mut p, mut d) = (vec![], vec![]);
        n.layout(Rect::new(0.0, 10.0, 101.0, 101.0), 1.0, &mut p, &mut d);
        assert_eq!(p[0].1, Rect::new(0.0, 10.0, 50.0, 101.0));
        assert_eq!(p[1].1, Rect::new(51.0, 10.0, 50.0, 25.0));
        assert_eq!(p[2].1, Rect::new(51.0, 36.0, 50.0, 75.0));
        assert_eq!(d.len(), 2);
        let n = n.remove(2).unwrap();
        assert_eq!(n.leaves(), [1, 3]);
        assert!(n.remove(1).unwrap().remove(3).is_none());
    }
}
