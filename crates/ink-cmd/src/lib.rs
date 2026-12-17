//! ink-cmd：命令 + 增量撤销栈。
//! 对应 Inkscape src/actions 的语义：所有编辑都是可撤销的显式命令。

use ink_core::{Document, Layer, Shape};

#[derive(Clone, Debug)]
pub enum Command {
    Insert {
        layer: usize,
        index: usize,
        shape: Shape,
    },
    Delete {
        layer: usize,
        index: usize,
        shape: Shape,
    },
    Replace {
        layer: usize,
        index: usize,
        before: Shape,
        after: Shape,
    },
    /// 组合命令（如一次涂抹删掉多个对象），撤销时逆序回滚。
    Batch(Vec<Command>),
    /// 新建图层
    LayerAdd { index: usize, layer: Layer },
    /// 删除图层（连同其中对象）
    LayerRemove { index: usize, layer: Layer },
    /// 图层属性变更（改名 / 显隐），只写可变字段，不动 shapes
    LayerSet { index: usize, before: Layer, after: Layer },
    /// 对象换层或调整前后顺序
    ShapeMove {
        from_layer: usize,
        from_index: usize,
        to_layer: usize,
        to_index: usize,
    },
}

fn move_shape(doc: &mut Document, a_layer: usize, a_index: usize, b_layer: usize, b_index: usize) {
    if a_layer >= doc.layers.len() || a_index >= doc.layers[a_layer].shapes.len() {
        return;
    }
    let s = doc.layers[a_layer].shapes.remove(a_index);
    if b_layer < doc.layers.len() {
        let i = b_index.min(doc.layers[b_layer].shapes.len());
        doc.layers[b_layer].shapes.insert(i, s);
    }
}

impl Command {
    fn redo(&self, doc: &mut Document) {
        match self {
            Command::Insert { layer, index, shape } => doc.insert_shape(*layer, *index, shape.clone()),
            Command::Delete { layer, index, .. } => {
                if let Some(l) = doc.layers.get_mut(*layer) {
                    if *index < l.shapes.len() {
                        l.shapes.remove(*index);
                    }
                }
            }
            Command::Replace { layer, index, after, .. } => {
                if let Some(l) = doc.layers.get_mut(*layer) {
                    if let Some(s) = l.shapes.get_mut(*index) {
                        *s = after.clone();
                    }
                }
            }
            Command::Batch(v) => {
                for c in v {
                    c.redo(doc);
                }
            }
            Command::LayerAdd { index, layer } => {
                let i = (*index).min(doc.layers.len());
                doc.layers.insert(i, layer.clone());
            }
            Command::LayerRemove { index, .. } => {
                if *index < doc.layers.len() && doc.layers.len() > 1 {
                    doc.layers.remove(*index);
                    if doc.active >= doc.layers.len() {
                        doc.active = doc.layers.len() - 1;
                    }
                }
            }
            Command::LayerSet { index, after, .. } => {
                if let Some(l) = doc.layers.get_mut(*index) {
                    l.name = after.name.clone();
                    l.visible = after.visible;
                }
            }
            Command::ShapeMove {
                from_layer,
                from_index,
                to_layer,
                to_index,
            } => move_shape(doc, *from_layer, *from_index, *to_layer, *to_index),
        }
    }

    fn undo(&self, doc: &mut Document) {
        match self {
            Command::Insert { layer, index, .. } => {
                if let Some(l) = doc.layers.get_mut(*layer) {
                    if *index < l.shapes.len() {
                        l.shapes.remove(*index);
                    }
                }
            }
            Command::Delete { layer, index, shape } => doc.insert_shape(*layer, *index, shape.clone()),
            Command::Replace { layer, index, before, .. } => {
                if let Some(l) = doc.layers.get_mut(*layer) {
                    if let Some(s) = l.shapes.get_mut(*index) {
                        *s = before.clone();
                    }
                }
            }
            Command::Batch(v) => {
                for c in v.iter().rev() {
                    c.undo(doc);
                }
            }
            Command::LayerAdd { index, .. } => {
                if *index < doc.layers.len() && doc.layers.len() > 1 {
                    doc.layers.remove(*index);
                    if doc.active >= doc.layers.len() {
                        doc.active = doc.layers.len() - 1;
                    }
                }
            }
            Command::LayerRemove { index, layer } => {
                let i = (*index).min(doc.layers.len());
                doc.layers.insert(i, layer.clone());
            }
            Command::LayerSet { index, before, .. } => {
                if let Some(l) = doc.layers.get_mut(*index) {
                    l.name = before.name.clone();
                    l.visible = before.visible;
                }
            }
            Command::ShapeMove {
                from_layer,
                from_index,
                to_layer,
                to_index,
            } => move_shape(doc, *to_layer, *to_index, *from_layer, *from_index),
        }
    }
}

#[derive(Default)]
pub struct History {
    undo: Vec<Command>,
    redo: Vec<Command>,
    limit: usize,
}

impl History {
    pub fn new(limit: usize) -> Self {
        Self {
            undo: Vec::new(),
            redo: Vec::new(),
            limit: if limit == 0 { 200 } else { limit },
        }
    }

    pub fn push(&mut self, doc: &mut Document, cmd: Command) {
        cmd.redo(doc);
        self.undo.push(cmd);
        self.redo.clear();
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
    }

    /// 记录一条「效果已经施加过」的命令：只入栈，不重放。
    /// 用于连续拖动结束后一次性提交的变换。
    pub fn push_committed(&mut self, _doc: &mut Document, cmd: Command) {
        self.undo.push(cmd);
        self.redo.clear();
        if self.undo.len() > self.limit {
            self.undo.remove(0);
        }
    }

    pub fn undo(&mut self, doc: &mut Document) -> bool {
        match self.undo.pop() {
            Some(cmd) => {
                cmd.undo(doc);
                self.redo.push(cmd);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self, doc: &mut Document) -> bool {
        match self.redo.pop() {
            Some(cmd) => {
                cmd.redo(doc);
                self.undo.push(cmd);
                true
            }
            None => false,
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
    pub fn depth(&self) -> usize {
        self.undo.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::{ShapeKind, Style};
    use ink_geom::Affine;
    use ink_geom::Point;

    fn rect(w: f64, h: f64) -> ShapeKind {
        ShapeKind::Rect { w, h, rx: 0.0 }
    }

    #[test]
    fn insert_undo_redo() {
        let mut doc = Document::new();
        let mut h = History::new(50);
        let id = doc.alloc_id();
        let shape = Shape {
            id,
            kind: rect(10.0, 10.0),
            transform: Affine::translate((5.0, 5.0)),
            style: Style::default(),
            name: String::new(),
            visible: true,
        };
        h.push(
            &mut doc,
            Command::Insert {
                layer: 0,
                index: 0,
                shape,
            },
        );
        assert_eq!(doc.shape_count(), 1);
        assert!(h.undo(&mut doc));
        assert_eq!(doc.shape_count(), 0);
        assert!(h.redo(&mut doc));
        assert_eq!(doc.shape_count(), 1);
        assert!(doc.topmost_at(Point::new(6.0, 6.0), 0.0).is_some());
    }

    #[test]
    fn replace_undo_restores() {
        let mut doc = Document::new();
        let mut h = History::new(50);
        let id = doc.add_shape(rect(10.0, 10.0), Affine::IDENTITY, Style::default());
        let before = doc.shape(id).unwrap().clone();
        let mut after = before.clone();
        after.transform = Affine::translate((50.0, 0.0));
        h.push(
            &mut doc,
            Command::Replace {
                layer: 0,
                index: 0,
                before,
                after,
            },
        );
        assert!((doc.shape(id).unwrap().transform.as_coeffs()[4] - 50.0).abs() < 1e-9);
        h.undo(&mut doc);
        assert!(doc.shape(id).unwrap().transform.as_coeffs()[4].abs() < 1e-9);
    }

    #[test]
    fn delete_undo_restores_index() {
        let mut doc = Document::new();
        let mut h = History::new(50);
        doc.add_shape(rect(1.0, 1.0), Affine::IDENTITY, Style::default());
        let second = doc.add_shape(rect(2.0, 2.0), Affine::IDENTITY, Style::default());
        let (l, i, s) = doc.remove_shape(second).unwrap();
        h.push(
            &mut doc,
            Command::Delete {
                layer: l,
                index: i,
                shape: s,
            },
        );
        assert_eq!(doc.shape_count(), 1);
        h.undo(&mut doc);
        assert_eq!(doc.shape_count(), 2);
        assert!(doc.shape(second).is_some());
    }

    #[test]
    fn layer_add_remove_undo() {
        let mut doc = Document::new();
        let mut h = History::new(50);
        let layer = Layer {
            id: 99,
            name: "线稿".to_string(),
            shapes: Vec::new(),
            visible: true,
        };
        h.push(&mut doc, Command::LayerAdd { index: 1, layer });
        assert_eq!(doc.layers.len(), 2);
        assert_eq!(doc.layers[1].name, "线稿");
        h.undo(&mut doc);
        assert_eq!(doc.layers.len(), 1);
        h.redo(&mut doc);
        assert_eq!(doc.layers.len(), 2);
    }

    #[test]
    fn layer_visibility_undo() {
        let mut doc = Document::new();
        let mut h = History::new(50);
        let before = doc.layers[0].clone();
        let mut after = before.clone();
        after.visible = false;
        h.push(
            &mut doc,
            Command::LayerSet {
                index: 0,
                before,
                after,
            },
        );
        assert!(!doc.layers[0].visible);
        h.undo(&mut doc);
        assert!(doc.layers[0].visible);
    }

    #[test]
    fn shape_move_cross_layer_undo() {
        let mut doc = Document::new();
        let mut h = History::new(50);
        let id = doc.add_shape(rect(10.0, 10.0), Affine::IDENTITY, Style::default());
        let layer = Layer {
            id: 77,
            name: "B".to_string(),
            shapes: Vec::new(),
            visible: true,
        };
        h.push(&mut doc, Command::LayerAdd { index: 1, layer });
        assert_eq!(doc.layers[0].shapes.len(), 1);
        h.push(
            &mut doc,
            Command::ShapeMove {
                from_layer: 0,
                from_index: 0,
                to_layer: 1,
                to_index: 0,
            },
        );
        assert_eq!(doc.layers[0].shapes.len(), 0);
        assert_eq!(doc.layers[1].shapes.len(), 1);
        assert!(doc.shape(id).is_some());
        h.undo(&mut doc);
        assert_eq!(doc.layers[0].shapes.len(), 1);
        assert_eq!(doc.layers[1].shapes.len(), 0);
    }
}
