//! 工具状态机与引擎：纯 Rust，不依赖 wasm，便于原生测试与原生后端复用。

use ink_cmd::{Command, History};
use ink_core::{
    frame_json, linear_fade, radial_fade, Color, DisplayItem, Document, Layer, LineCap, LineJoin,
    Paint, Shape, ShapeKind, Style, Viewport,
};
use ink_geom::{smooth, stroke_outline, simplify, Affine, BezPath, Point, Rect, Sample, Shape as _, Vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tool {
    Select,
    Pencil,
    Eraser,
    Rect,
    Ellipse,
    Node,
    /// 钢笔（贝塞尔曲线）
    Pen,
    /// 抓手（平移画布）
    Hand,
}

impl Tool {
    pub fn from_str(s: &str) -> Tool {
        match s {
            "pencil" | "draw" => Tool::Pencil,
            "eraser" => Tool::Eraser,
            "rect" => Tool::Rect,
            "ellipse" => Tool::Ellipse,
            "node" => Tool::Node,
            "pen" | "curve" | "bezier" => Tool::Pen,
            "hand" | "pan" => Tool::Hand,
            _ => Tool::Select,
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Tool::Select => "select",
            Tool::Pencil => "pencil",
            Tool::Eraser => "eraser",
            Tool::Rect => "rect",
            Tool::Ellipse => "ellipse",
            Tool::Node => "node",
            Tool::Pen => "pen",
            Tool::Hand => "hand",
        }
    }
}

enum Drag {
    /// 移动一批已选对象（快照用于一次撤销）
    Move {
        start: Point,
        before: Vec<(usize, usize, Shape)>,
    },
    /// 框选
    Marquee {
        start: Point,
        cur: Point,
        additive: bool,
    },
    /// 拖动锚点
    Node {
        id: u64,
        idx: usize,
        before: Shape,
        last: Point,
    },
    /// 拉出矩形/椭圆
    Create { start: Point },
}

#[derive(Clone, Debug)]
pub struct PenAnchor {
    pub p: Point,
    /// 出手柄（绝对坐标）
    pub h_out: Option<Point>,
    /// 入手柄（绝对坐标）
    pub h_in: Option<Point>,
}

pub struct Engine {
    pub doc: Document,
    pub history: History,
    pub view: Viewport,
    pub tool: Tool,
    pub color: Color,
    pub width: f64,
    pub canvas: (f64, f64),
    stroke: Vec<Sample>,
    preview: Option<Shape>,
    drag: Option<Drag>,
    /// 选中集合，最后一个是「主选中」，手柄只针对它
    sel: Vec<u64>,
    eraser_last: Option<Point>,
    /// 填充模式：0 纯色 / 1 线性渐变 / 2 径向渐变
    fill_mode: u8,
    /// 渐变方向反向
    grad_reverse: bool,
    /// 新对象的描边样式默认值
    paint_cap: LineCap,
    paint_join: LineJoin,
    paint_dash: Vec<f64>,
    /// 新对象是否带描边
    stroke_on: bool,
    /// 描边颜色（与填充色分开，默认墨黑）
    stroke_color: Color,
    /// 变换过程中的原始对象快照（一次拖动只产生一条撤销记录）
    xform: Option<Vec<(usize, usize, Shape)>>,
    /// 钢笔正在收集的锚点（文档坐标，含两侧控制点）
    pen: Vec<PenAnchor>,
    /// 钢笔正在拉控制点
    pen_drag: bool,
    /// 抓手拖动起点（屏幕坐标）
    pan_from: Option<Point>,
    pub dirty: bool,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    pub fn new() -> Self {
        Self {
            doc: Document::new(),
            history: History::new(200),
            view: Viewport::default(),
            tool: Tool::Pencil,
            color: Color::rgb(28, 30, 36),
            width: 3.0,
            canvas: (1200.0, 1600.0),
            stroke: Vec::new(),
            preview: None,
            drag: None,
            sel: Vec::new(),
            eraser_last: None,
            fill_mode: 0,
            grad_reverse: false,
            paint_cap: LineCap::Round,
            paint_join: LineJoin::Round,
            paint_dash: Vec::new(),
            stroke_on: false,
            stroke_color: Color::rgb(28, 30, 36),
            xform: None,
            pen: Vec::new(),
            pen_drag: false,
            pan_from: None,
            dirty: true,
        }
    }

    pub fn set_canvas(&mut self, w: f64, h: f64) {
        self.canvas = (w.max(1.0), h.max(1.0));
        self.dirty = true;
    }

    pub fn set_tool(&mut self, t: &str) {
        let next = Tool::from_str(t);
        if self.tool == Tool::Pen && next != Tool::Pen && self.pen.len() >= 2 {
            self.commit_pen(false);
        }
        self.tool = next;
        self.stroke.clear();
        self.drag = None;
        self.dirty = true;
    }

    pub fn set_color(&mut self, hex: &str) {
        if let Some(c) = Color::parse(hex) {
            self.color = c;
        }
    }

    pub fn set_width(&mut self, w: f64) {
        self.width = w.clamp(0.5, 80.0);
    }

    pub fn selection(&self) -> Option<u64> {
        self.sel.last().copied()
    }

    pub fn sel_one(&self) -> Option<u64> {
        self.sel.last().copied()
    }

    pub fn selection_list(&self) -> Vec<u64> {
        self.sel.clone()
    }

    pub fn is_selected(&self, id: u64) -> bool {
        self.sel.contains(&id)
    }

    /// 只选中一个（替换整个集合）
    pub fn select_only(&mut self, id: u64) {
        self.sel.clear();
        self.sel.push(id);
        self.dirty = true;
    }

    /// 加选 / 减选
    pub fn toggle_select(&mut self, id: u64) {
        if let Some(pos) = self.sel.iter().position(|&x| x == id) {
            self.sel.remove(pos);
        } else {
            self.sel.push(id);
        }
        self.dirty = true;
    }

    fn paint_for_fill(&self) -> Paint {
        match self.fill_mode {
            1 => linear_fade(self.color, self.grad_reverse),
            2 => radial_fade(self.color, self.grad_reverse),
            _ => Paint::solid(self.color),
        }
    }

    fn style_for_fill(&self) -> Style {
        Style {
            fill: Some(self.paint_for_fill()),
            stroke: if self.stroke_on {
                Some(Paint::solid(self.stroke_color))
            } else {
                None
            },
            stroke_width: self.width.max(0.6),
            opacity: 1.0,
            cap: self.paint_cap,
            join: self.paint_join,
            dash: self.paint_dash.clone(),
        }
    }

    pub fn set_fill_mode(&mut self, mode: u8) {
        self.fill_mode = mode.min(2);
        self.dirty = true;
    }

    /// 对当前选中的每个对象套用样式改动，返回改动个数（一条撤销）
    fn apply_style_to_selection(&mut self, f: impl Fn(&mut Style)) -> usize {
        let snap = self.snapshot_selection();
        let mut cmds = Vec::new();
        for (li, si, before) in snap {
            let mut after = before.clone();
            f(&mut after.style);
            if let Some(cur) = self.doc.layers.get_mut(li).and_then(|l| l.shapes.get_mut(si)) {
                cur.style = after.style.clone();
            }
            cmds.push(Command::Replace {
                layer: li,
                index: si,
                before,
                after,
            });
        }
        if !cmds.is_empty() {
            self.history.push(&mut self.doc, Command::Batch(cmds));
            self.dirty = true;
        }
        self.sel.len()
    }

    /// 开关描边：同时作用于已选对象与新对象
    pub fn set_stroke_on(&mut self, on: bool) -> usize {
        self.stroke_on = on;
        let color = self.color;
        let w = self.width.max(0.6);
        self.apply_style_to_selection(|st| {
            st.stroke = if on { Some(Paint::solid(color)) } else { None };
            if on {
                st.stroke_width = w;
            }
        })
    }

    /// 设置描边颜色：作用于选中对象与之后新建的对象
    pub fn set_stroke_color(&mut self, hex: &str) -> usize {
        let c = match Color::parse(hex) {
            Some(c) => c,
            None => return 0,
        };
        self.stroke_color = c;
        self.apply_style_to_selection(|st| {
            if st.stroke.is_some() {
                st.stroke = Some(Paint::solid(c));
            }
        })
    }

    pub fn stroke_on(&self) -> bool {
        self.stroke_on
    }

    /// 虚线预设：0 实线 1 虚线 2 点线 3 点划线
    pub fn set_dash(&mut self, preset: u8) -> usize {
        let d: Vec<f64> = match preset {
            1 => vec![10.0, 6.0],
            2 => vec![0.6, 5.0],
            3 => vec![12.0, 5.0, 0.6, 5.0],
            _ => Vec::new(),
        };
        self.paint_dash = d.clone();
        let dotted = !d.is_empty() && d.iter().any(|v| *v < 1.0);
        self.apply_style_to_selection(|st| {
            st.dash = d.clone();
            if dotted {
                st.cap = LineCap::Round;
            }
        });
        self.dirty = true;
        preset.min(3) as usize
    }

    pub fn set_cap(&mut self, mode: u8) -> usize {
        let cap = match mode {
            0 => LineCap::Butt,
            2 => LineCap::Square,
            _ => LineCap::Round,
        };
        self.paint_cap = cap;
        self.apply_style_to_selection(|st| st.cap = cap);
        self.dirty = true;
        mode.min(2) as usize
    }

    pub fn set_join(&mut self, mode: u8) -> usize {
        let join = match mode {
            0 => LineJoin::Miter,
            2 => LineJoin::Bevel,
            _ => LineJoin::Round,
        };
        self.paint_join = join;
        self.apply_style_to_selection(|st| st.join = join);
        self.dirty = true;
        mode.min(2) as usize
    }

    /// 描边转路径：把选中对象的描边轮廓变成填充路径，原对象样式换掉
    pub fn stroke_to_path(&mut self) -> usize {
        let snap = self.snapshot_selection();
        let mut cmds = Vec::new();
        for (li, si, before) in snap {
            let paint = match before.style.stroke.clone() {
                Some(p) => p,
                None => continue,
            };
            let pts = before.contour(64);
            if pts.len() < 2 {
                continue;
            }
            let samples: Vec<Sample> = pts.iter().map(|p| Sample::new(p.x, p.y, 1.0)).collect();
            let outline = stroke_outline(&samples, before.style.stroke_width.max(0.4), 1.0);
            if outline.elements().is_empty() {
                continue;
            }
            let mut after = before.clone();
            after.kind = ShapeKind::Path(outline);
            after.style.fill = Some(paint);
            after.style.stroke = None;
            after.style.dash = Vec::new();
            if let Some(cur) = self.doc.layers.get_mut(li).and_then(|l| l.shapes.get_mut(si)) {
                *cur = after.clone();
            }
            cmds.push(Command::Replace {
                layer: li,
                index: si,
                before,
                after,
            });
        }
        if cmds.is_empty() {
            return 0;
        }
        let n = cmds.len();
        self.history.push(&mut self.doc, Command::Batch(cmds));
        self.dirty = true;
        n
    }

    pub fn set_gradient_reverse(&mut self, rev: bool) {
        self.grad_reverse = rev;
        self.dirty = true;
    }

    pub fn fill_mode(&self) -> u8 {
        self.fill_mode
    }

    // ---------- 钢笔（贝塞尔） ----------

    fn pen_down(&mut self, p: Point) {
        if self.pen.len() >= 2 {
            let first = self.pen[0].p;
            if (first - p).hypot() * self.view.scale < 18.0 {
                self.commit_pen(true);
                return;
            }
        }
        self.pen.push(PenAnchor {
            p,
            h_out: None,
            h_in: None,
        });
        self.pen_drag = true;
    }

    fn pen_move(&mut self, p: Point) {
        if !self.pen_drag {
            return;
        }
        if let Some(last) = self.pen.last_mut() {
            // 拖出对称控制点，形成平滑锚点
            let d = p - last.p;
            if d.hypot() * self.view.scale > 2.0 {
                last.h_out = Some(p);
                last.h_in = Some(last.p - d);
            }
        }
    }

    /// 由当前锚点生成贝塞尔路径
    fn pen_path(&self, closed: bool) -> Option<BezPath> {
        if self.pen.len() < 2 {
            return None;
        }
        let mut bp = BezPath::new();
        bp.move_to(self.pen[0].p);
        for i in 1..self.pen.len() {
            let a = &self.pen[i - 1];
            let b = &self.pen[i];
            match (a.h_out, b.h_in) {
                (Some(c1), Some(c2)) => bp.curve_to(c1, c2, b.p),
                (Some(c1), None) => bp.curve_to(c1, b.p, b.p),
                (None, Some(c2)) => bp.curve_to(a.p, c2, b.p),
                (None, None) => bp.line_to(b.p),
            }
        }
        if closed && self.pen.len() >= 3 {
            let a = self.pen.last().unwrap();
            let b = &self.pen[0];
            match (a.h_out, b.h_in) {
                (Some(c1), Some(c2)) => bp.curve_to(c1, c2, b.p),
                (Some(c1), None) => bp.curve_to(c1, b.p, b.p),
                (None, Some(c2)) => bp.curve_to(a.p, c2, b.p),
                (None, None) => bp.line_to(b.p),
            }
            bp.close_path();
        }
        Some(bp)
    }

    /// 结束当前钢笔路径并落成对象
    pub fn commit_pen(&mut self, closed: bool) -> Option<u64> {
        let path = self.pen_path(closed)?;
        self.pen.clear();
        self.pen_drag = false;
        let mut style = self.style_for_fill();
        if !closed {
            // 开放路径用描边表现线条本身
            style.fill = None;
            style.stroke = Some(Paint::solid(self.color));
            style.stroke_width = self.width.max(0.6);
        }
        let id = self.doc.alloc_id();
        let shape = Shape {
            id,
            kind: ShapeKind::Path(path),
            transform: Affine::IDENTITY,
            style,
            name: String::new(),
            visible: true,
        };
        let li = self.doc.active;
        let idx = self.doc.layers[li].shapes.len();
        self.history.push(
            &mut self.doc,
            Command::Insert {
                layer: li,
                index: idx,
                shape,
            },
        );
        self.select_only(id);
        self.dirty = true;
        Some(id)
    }

    pub fn pen_active(&self) -> bool {
        self.pen.len() >= 2
    }

    /// 放弃当前钢笔路径
    pub fn cancel_pen(&mut self) {
        self.pen.clear();
        self.pen_drag = false;
        self.dirty = true;
    }

    // ---------- 输入 ----------

    pub fn pointer_down(&mut self, sx: f64, sy: f64, pressure: f64, kind: &str, additive: bool) {
        let p = self.view.to_doc(sx, sy);
        let pr = norm_pressure(pressure, kind);
        self.dirty = true;

        if self.tool == Tool::Hand {
            self.pan_from = Some(Point::new(sx, sy));
            return;
        }
        if self.tool == Tool::Pen {
            self.pen_down(p);
            return;
        }

        match self.tool {
            Tool::Pencil => {
                self.stroke.clear();
                self.stroke.push(Sample::new(p.x, p.y, pr));
            }
            Tool::Eraser => {
                self.eraser_last = Some(p);
                self.erase_step(p);
            }
            Tool::Rect | Tool::Ellipse => {
                self.drag = Some(Drag::Create { start: p });
            }
            Tool::Pen | Tool::Hand => {}
            Tool::Select | Tool::Node => {
                if self.tool == Tool::Node {
                    if let Some(hit) = self.anchor_hit(p) {
                        if let Some(sh) = self.doc.shape(hit.0) {
                            self.drag = Some(Drag::Node {
                                id: hit.0,
                                idx: hit.1,
                                before: sh.clone(),
                                last: p,
                            });
                        }
                        self.dirty = true;
                        return;
                    }
                }
                let pad = 6.0 / self.view.scale;
                match self.doc.topmost_at(p, pad) {
                    Some(id) => {
                        if additive {
                            self.toggle_select(id);
                        } else if !self.is_selected(id) {
                            self.select_only(id);
                        }
                        // 拖动整批选中对象
                        let before = self.snapshot_selection();
                        if !before.is_empty() {
                            self.drag = Some(Drag::Move { start: p, before });
                        }
                    }
                    None => {
                        if !additive {
                            self.sel.clear();
                        }
                        self.drag = Some(Drag::Marquee {
                            start: p,
                            cur: p,
                            additive,
                        });
                    }
                }
            }
        }
    }

    pub fn pointer_move(&mut self, sx: f64, sy: f64, pressure: f64, kind: &str) {
        let p = self.view.to_doc(sx, sy);
        let pr = norm_pressure(pressure, kind);
        self.dirty = true;

        if self.tool == Tool::Hand {
            if let Some(last) = self.pan_from {
                self.view.pan(sx - last.x, sy - last.y);
                self.pan_from = Some(Point::new(sx, sy));
            }
            return;
        }
        if self.tool == Tool::Pen {
            self.pen_move(p);
            return;
        }

        match self.tool {
            Tool::Pencil => {
                if let Some(last) = self.stroke.last() {
                    let d = (Point::new(last.x, last.y) - p).hypot();
                    if d * self.view.scale < 0.8 {
                        return;
                    }
                }
                self.stroke.push(Sample::new(p.x, p.y, pr));
            }
            Tool::Eraser => {
                let need = (self.width * 0.6).max(4.0) / self.view.scale;
                let far = match self.eraser_last {
                    Some(l) => (l - p).hypot() > need,
                    None => true,
                };
                if far {
                    self.eraser_last = Some(p);
                    self.erase_step(p);
                }
            }
            Tool::Rect | Tool::Ellipse => {
                if let Some(Drag::Create { start }) = self.drag {
                    self.preview_create(start, p);
                }
            }
            Tool::Pen | Tool::Hand => {}
            Tool::Select | Tool::Node => match self.drag.take() {
                Some(Drag::Move { start, before }) => {
                    let d = Affine::translate(p - start);
                    for (li, si, sh0) in &before {
                        if let Some(sh) = self.doc.layers.get_mut(*li).and_then(|l| l.shapes.get_mut(*si)) {
                            sh.transform = sh0.transform * d;
                        }
                    }
                    self.drag = Some(Drag::Move { start, before });
                }
                Some(Drag::Marquee {
                    start,
                    additive,
                    ..
                }) => {
                    // 边拖边高亮，松手即定稿
                    self.select_in_rect(
                        Rect::new(
                            start.x.min(p.x),
                            start.y.min(p.y),
                            start.x.max(p.x),
                            start.y.max(p.y),
                        ),
                        additive,
                    );
                    self.drag = Some(Drag::Marquee {
                        start,
                        cur: p,
                        additive,
                    });
                }
                Some(Drag::Node {
                    id,
                    idx,
                    before,
                    last,
                }) => {
                    let delta = p - last;
                    if let Some(sh) = self.doc.shape_mut(id) {
                        sh.move_anchor(idx, delta);
                    }
                    self.drag = Some(Drag::Node {
                        id,
                        idx,
                        before,
                        last: p,
                    });
                }
                other => {
                    self.drag = other;
                }
            },
        }
    }

    pub fn pointer_up(&mut self, _sx: f64, _sy: f64) {
        self.dirty = true;
        self.pan_from = None;
        if self.tool == Tool::Pen {
            self.pen_drag = false;
            return;
        }
        match self.tool {
            Tool::Pencil => {
                if self.stroke.len() >= 1 {
                    let sm = smooth(&self.stroke, 0.55);
                    let sp = simplify(&sm, 0.45);
                    let outline = stroke_outline(&sp, self.width, 1.8);
                    let style = self.style_for_fill();
                    let id = self.doc.alloc_id();
                    let shape = Shape {
                        id,
                        kind: ShapeKind::Path(outline),
                        transform: Affine::IDENTITY,
                        style,
                        name: String::new(),
                        visible: true,
                    };
                    let li = self.doc.active;
                    let idx = self.doc.layers[li].shapes.len();
                    self.history.push(
                        &mut self.doc,
                        Command::Insert {
                            layer: li,
                            index: idx,
                            shape,
                        },
                    );
                    self.select_only(id);
                }
                self.stroke.clear();
            }
            Tool::Rect | Tool::Ellipse => {
                if let Some(Drag::Create { start }) = self.drag.take() {
                    let _ = start;
                    if let Some(sh) = self.preview.take() {
                        let id = self.doc.alloc_id();
                        let mut shape = sh;
                        shape.id = id;
                        let li = self.doc.active;
                        let idx = self.doc.layers[li].shapes.len();
                        self.history.push(
                            &mut self.doc,
                            Command::Insert {
                                layer: li,
                                index: idx,
                                shape,
                            },
                        );
                        self.select_only(id);
                    }
                }
                self.preview = None;
            }
            Tool::Pen | Tool::Hand => {}
            Tool::Select | Tool::Node => {
                if let Some(d) = self.drag.take() {
                    match d {
                        Drag::Move { before, .. } => {
                            let mut cmds = Vec::new();
                            for (l, i, sh0) in before {
                                if let Some(cur) =
                                    self.doc.layers.get(l).and_then(|x| x.shapes.get(i)).cloned()
                                {
                                    if cur.transform.as_coeffs() != sh0.transform.as_coeffs() {
                                        cmds.push(Command::Replace {
                                            layer: l,
                                            index: i,
                                            before: sh0,
                                            after: cur,
                                        });
                                    }
                                }
                            }
                            if !cmds.is_empty() {
                                self.history.push_committed(&mut self.doc, Command::Batch(cmds));
                            }
                        }
                        Drag::Node { id, before, .. } => {
                            if let (Some((l, i)), Some(after)) =
                                (self.doc.locate(id), self.doc.shape(id).cloned())
                            {
                                self.history.push(
                                    &mut self.doc,
                                    Command::Replace {
                                        layer: l,
                                        index: i,
                                        before,
                                        after,
                                    },
                                );
                            }
                        }
                        Drag::Marquee {
                            start, cur, additive, ..
                        } => {
                            let r = Rect::new(
                                start.x.min(cur.x),
                                start.y.min(cur.y),
                                start.x.max(cur.x),
                                start.y.max(cur.y),
                            );
                            // 轻点（几乎没拖动）当作点空白处，取消选择
                            if r.width() * self.view.scale < 3.0
                                && r.height() * self.view.scale < 3.0
                            {
                                self.sel.clear();
                            } else {
                                self.select_in_rect(r, additive);
                            }
                        }
                        Drag::Create { .. } => {}
                    }
                }
            }
            Tool::Eraser => {
                self.eraser_last = None;
            }
        }
    }

    /// 手势抢占（双指缩放等）时取消当前未完成的操作，不留垃圾对象。
    pub fn pointer_cancel(&mut self) {
        self.stroke.clear();
        self.preview = None;
        if let Some(d) = self.drag.take() {
            match d {
                Drag::Move { before, .. } => {
                    for (l, i, sh0) in before {
                        if let Some(s) = self.doc.layers.get_mut(l).and_then(|x| x.shapes.get_mut(i)) {
                            *s = sh0;
                        }
                    }
                }
                Drag::Node { id, before, .. } => {
                    if let Some(s) = self.doc.shape_mut(id) {
                        *s = before;
                    }
                }
                Drag::Create { .. } | Drag::Marquee { .. } => {}
            }
        }
        self.dirty = true;
    }

    fn preview_create(&mut self, start: Point, p: Point) {
        let (x0, y0) = (start.x.min(p.x), start.y.min(p.y));
        let w = (p.x - start.x).abs();
        let h = (p.y - start.y).abs();
        let style = Style {
            fill: Some(self.paint_for_fill()),
            stroke: if self.stroke_on {
                Some(Paint::solid(self.stroke_color))
            } else {
                None
            },
            stroke_width: self.width.max(0.6),
            opacity: 0.85,
            cap: self.paint_cap,
            join: self.paint_join,
            dash: self.paint_dash.clone(),
        };
        let kind = if self.tool == Tool::Rect {
            ShapeKind::Rect { w, h, rx: 0.0 }
        } else {
            ShapeKind::Ellipse {
                rx: w * 0.5,
                ry: h * 0.5,
            }
        };
        let tr = if self.tool == Tool::Rect {
            Affine::translate((x0, y0))
        } else {
            Affine::translate((x0 + w * 0.5, y0 + h * 0.5))
        };
        self.preview = Some(Shape {
            id: 0,
            kind,
            transform: tr,
            style,
            name: String::new(),
            visible: true,
        });
    }

    fn erase_step(&mut self, p: Point) {
        let r = (self.width * 0.7).max(5.0) / self.view.scale.max(0.05);
        // 先收集，再按索引倒序构造命令：倒序删除不会让低位索引偏移，
        // 撤销时逆序插回，位置仍然正确。
        let mut targets: Vec<(usize, usize, Shape)> = Vec::new();
        for (li, l) in self.doc.layers.iter().enumerate() {
            for (si, s) in l.shapes.iter().enumerate() {
                if s.bbox().inflate(r, r).contains(p) {
                    targets.push((li, si, s.clone()));
                }
            }
        }
        if targets.is_empty() {
            return;
        }
        targets.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        let mut cmds = Vec::new();
        let mut hit_sel = false;
        for (li, si, sh) in targets {
            if self.is_selected(sh.id) {
                hit_sel = true;
            }
            cmds.push(Command::Delete {
                layer: li,
                index: si,
                shape: sh,
            });
        }
        if hit_sel {
            self.sel.clear();
        }
        if !cmds.is_empty() {
            self.history.push(&mut self.doc, Command::Batch(cmds));
        }
    }

    fn anchor_hit(&self, p: Point) -> Option<(u64, usize)> {
        let id = self.sel_one()?;
        let sh = self.doc.shape(id)?;
        let tol = 16.0 / self.view.scale;
        let mut best: Option<(f64, usize)> = None;
        for (i, (x, y)) in sh.world_anchors().iter().enumerate() {
            let d = (Point::new(*x, *y) - p).hypot();
            if d < tol && best.map(|(bd, _)| d < bd).unwrap_or(true) {
                best = Some((d, i));
            }
        }
        best.map(|(_, i)| (id, i))
    }

    pub fn select_at(&mut self, sx: f64, sy: f64) -> bool {
        let p = self.view.to_doc(sx, sy);
        let pad = 6.0 / self.view.scale;
        match self.doc.topmost_at(p, pad) {
            Some(id) => {
                self.select_only(id);
                self.dirty = true;
                true
            }
            None => {
                self.sel.clear();
                self.dirty = true;
                false
            }
        }
    }

    pub fn select_id(&mut self, id: u64) {
        if self.doc.shape(id).is_some() {
            self.select_only(id);
            self.dirty = true;
        }
    }

    /// 全选当前可见图层里的可见对象
    pub fn select_all(&mut self) {
        self.sel.clear();
        for l in self.doc.layers.iter().filter(|l| l.visible) {
            for s in l.shapes.iter().filter(|s| s.visible) {
                self.sel.push(s.id);
            }
        }
        self.dirty = true;
    }

    pub fn clear_selection(&mut self) {
        self.sel.clear();
        self.dirty = true;
    }

    /// 选中对象的位置快照（层、索引、副本）
    fn snapshot_selection(&self) -> Vec<(usize, usize, Shape)> {
        let mut out = Vec::new();
        for (li, l) in self.doc.layers.iter().enumerate() {
            for (si, s) in l.shapes.iter().enumerate() {
                if self.sel.contains(&s.id) {
                    out.push((li, si, s.clone()));
                }
            }
        }
        out
    }

    /// 框选：与矩形相交即选中（不完全包含，平板上一划就中更顺手）
    pub fn select_in_rect(&mut self, r: Rect, additive: bool) {
        if !additive {
            self.sel.clear();
        }
        for l in self.doc.layers.iter().filter(|l| l.visible) {
            for s in l.shapes.iter().filter(|s| s.visible) {
                let b = s.bbox();
                if b.x1 >= r.x0 && b.x0 <= r.x1 && b.y1 >= r.y0 && b.y0 <= r.y1 {
                    if !self.sel.contains(&s.id) {
                        self.sel.push(s.id);
                    }
                }
            }
        }
        self.dirty = true;
    }

    pub fn delete_selected(&mut self) -> bool {
        if self.sel.is_empty() {
            return false;
        }
        let mut victims = self.snapshot_selection();
        // 倒序删除：低位索引不受影响
        victims.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        let mut cmds = Vec::new();
        for (l, i, sh) in victims {
            cmds.push(Command::Delete {
                layer: l,
                index: i,
                shape: sh,
            });
        }
        if cmds.is_empty() {
            return false;
        }
        self.history.push(&mut self.doc, Command::Batch(cmds));
        self.sel.clear();
        self.dirty = true;
        true
    }

    pub fn add_shape_at(&mut self, kind: ShapeKind, tr: Affine) -> u64 {
        let style = self.style_for_fill();
        let id = self.doc.alloc_id();
        let shape = Shape {
            id,
            kind,
            transform: tr,
            style,
            name: String::new(),
            visible: true,
        };
        let li = self.doc.active;
        let idx = self.doc.layers[li].shapes.len();
        self.history.push(
            &mut self.doc,
            Command::Insert {
                layer: li,
                index: idx,
                shape,
            },
        );
        self.select_only(id);
        self.dirty = true;
        id
    }

    // ---------- 图层与层级 ----------

    pub fn layers_json(&self) -> String {
        let mut s = String::from("{\"active\":");
        s.push_str(&self.doc.active.to_string());
        s.push_str(",\"layers\":[");
        for (i, l) in self.doc.layers.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(
                "{{\"i\":{},\"name\":\"{}\",\"visible\":{},\"count\":{}}}",
                i,
                l.name.replace('"', ""),
                l.visible,
                l.shapes.len()
            ));
        }
        s.push_str("]}");
        s
    }

    pub fn add_layer(&mut self) -> usize {
        let idx = self.doc.layers.len();
        let name = format!("图层 {}", idx + 1);
        let id = self.doc.alloc_id();
        let layer = Layer {
            id,
            name,
            shapes: Vec::new(),
            visible: true,
        };
        self.history
            .push(&mut self.doc, Command::LayerAdd { index: idx, layer });
        self.doc.active = idx;
        self.dirty = true;
        idx
    }

    pub fn delete_layer(&mut self, index: usize) -> bool {
        if self.doc.layers.len() <= 1 || index >= self.doc.layers.len() {
            return false;
        }
        let layer = self.doc.layers[index].clone();
        self.history
            .push(&mut self.doc, Command::LayerRemove { index, layer });
        if self.doc.active >= self.doc.layers.len() {
            self.doc.active = self.doc.layers.len() - 1;
        }
        if let Some(id) = self.sel_one() {
            if self.doc.shape(id).is_none() {
                self.sel.clear();
            }
        }
        self.dirty = true;
        true
    }

    pub fn toggle_layer(&mut self, index: usize) -> bool {
        if index >= self.doc.layers.len() {
            return false;
        }
        let before = self.doc.layers[index].clone();
        let mut after = before.clone();
        after.visible = !after.visible;
        self.history.push(
            &mut self.doc,
            Command::LayerSet {
                index,
                before,
                after,
            },
        );
        self.dirty = true;
        true
    }

    pub fn set_active_layer(&mut self, index: usize) {
        if index < self.doc.layers.len() {
            self.doc.active = index;
            self.dirty = true;
        }
    }

    pub fn raise_selected(&mut self) -> bool {
        let id = match self.sel_one() {
            Some(v) => v,
            None => return false,
        };
        let (fl, fi) = match self.doc.locate(id) {
            Some(v) => v,
            None => return false,
        };
        let len = self.doc.layers[fl].shapes.len();
        if fi + 1 >= len {
            return false;
        }
        self.history.push(
            &mut self.doc,
            Command::ShapeMove {
                from_layer: fl,
                from_index: fi,
                to_layer: fl,
                to_index: fi + 1,
            },
        );
        self.dirty = true;
        true
    }

    pub fn lower_selected(&mut self) -> bool {
        let id = match self.sel_one() {
            Some(v) => v,
            None => return false,
        };
        let (fl, fi) = match self.doc.locate(id) {
            Some(v) => v,
            None => return false,
        };
        if fi == 0 {
            return false;
        }
        self.history.push(
            &mut self.doc,
            Command::ShapeMove {
                from_layer: fl,
                from_index: fi,
                to_layer: fl,
                to_index: fi - 1,
            },
        );
        self.dirty = true;
        true
    }

    /// 把选中对象移到指定图层
    pub fn move_selected_to_layer(&mut self, layer: usize) -> bool {
        let id = match self.sel_one() {
            Some(v) => v,
            None => return false,
        };
        let (fl, fi) = match self.doc.locate(id) {
            Some(v) => v,
            None => return false,
        };
        if layer >= self.doc.layers.len() || layer == fl {
            return false;
        }
        let to_index = self.doc.layers[layer].shapes.len();
        self.history.push(
            &mut self.doc,
            Command::ShapeMove {
                from_layer: fl,
                from_index: fi,
                to_layer: layer,
                to_index,
            },
        );
        self.dirty = true;
        true
    }

    /// 缩放平移到内容充满画布
    pub fn fit_view(&mut self) {
        if let Some(b) = self.doc.content_bbox() {
            if b.width() > 0.5 && b.height() > 0.5 {
                let m = 40.0;
                let sx = (self.canvas.0 - m * 2.0) / b.width();
                let sy = (self.canvas.1 - m * 2.0) / b.height();
                let s = sx.min(sy).clamp(0.05, 8.0);
                self.view.scale = s;
                self.view.tx = (self.canvas.0 - b.width() * s) * 0.5 - b.x0 * s;
                self.view.ty = (self.canvas.1 - b.height() * s) * 0.5 - b.y0 * s;
                self.dirty = true;
                return;
            }
        }
        self.view = Viewport::default();
        self.dirty = true;
    }

    // ---------- 变换与再制 ----------

    /// 开始一次变换拖动：快照整批选中对象，松手只提交一条撤销
    pub fn xform_begin(&mut self) -> bool {
        let snap = self.snapshot_selection();
        if snap.is_empty() {
            return false;
        }
        self.xform = Some(snap);
        true
    }

    fn xform_apply(&mut self, m: Affine) -> bool {
        let snap = match self.xform.clone() {
            Some(v) => v,
            None => return false,
        };
        for (li, si, _before) in snap {
            if let Some(sh) = self.doc.layers.get_mut(li).and_then(|l| l.shapes.get_mut(si)) {
                // 前端按增量上报（每次都是相对上一帧的比值），这里左乘累计
                sh.transform = m * sh.transform;
            }
        }
        self.dirty = true;
        true
    }

    /// 以文档坐标 (ax, ay) 为锚点缩放
    pub fn xform_scale(&mut self, ax: f64, ay: f64, sx: f64, sy: f64) -> bool {
        let sx = sx.clamp(0.02, 50.0);
        let sy = sy.clamp(0.02, 50.0);
        let m = Affine::translate((ax, ay))
            * Affine::scale_non_uniform(sx, sy)
            * Affine::translate((-ax, -ay));
        self.xform_apply(m)
    }

    /// 以文档坐标 (cx, cy) 为圆心旋转，deg 为正顺时针
    pub fn xform_rotate(&mut self, cx: f64, cy: f64, deg: f64) -> bool {
        let m = Affine::translate((cx, cy))
            * Affine::rotate(deg.to_radians())
            * Affine::translate((-cx, -cy));
        self.xform_apply(m)
    }

    /// 结束变换，提交一条撤销记录
    pub fn xform_end(&mut self) -> bool {
        let snap = match self.xform.take() {
            Some(v) => v,
            None => return false,
        };
        let mut cmds = Vec::new();
        for (li, si, before) in snap {
            if let Some(after) = self.doc.layers.get(li).and_then(|l| l.shapes.get(si)).cloned() {
                if before.transform.as_coeffs() != after.transform.as_coeffs() {
                    cmds.push(Command::Replace {
                        layer: li,
                        index: si,
                        before,
                        after,
                    });
                }
            }
        }
        if cmds.is_empty() {
            return false;
        }
        self.history
            .push_committed(&mut self.doc, Command::Batch(cmds));
        self.dirty = true;
        true
    }

    /// 原地再制选中对象（偏移 dx, dy），返回新对象 id
    pub fn duplicate_selected(&mut self, dx: f64, dy: f64) -> Option<u64> {
        if self.sel.is_empty() {
            return None;
        }
        let snap = self.snapshot_selection();
        if snap.is_empty() {
            return None;
        }
        // 按层分组，层内升序插入并累计偏移，避免索引错位
        let mut by_layer: std::collections::BTreeMap<usize, Vec<(usize, Shape)>> =
            std::collections::BTreeMap::new();
        for (li, si, sh) in snap {
            by_layer.entry(li).or_default().push((si, sh));
        }
        let mut cmds = Vec::new();
        let mut new_ids = Vec::new();
        for (li, mut items) in by_layer {
            items.sort_by_key(|(si, _)| *si);
            for (k, (si, sh0)) in items.into_iter().enumerate() {
                let mut sh = sh0;
                sh.id = self.doc.alloc_id();
                sh.transform = Affine::translate((dx, dy)) * sh.transform;
                new_ids.push(sh.id);
                cmds.push(Command::Insert {
                    layer: li,
                    index: si + 1 + k,
                    shape: sh,
                });
            }
        }
        if cmds.is_empty() {
            return None;
        }
        self.history.push(&mut self.doc, Command::Batch(cmds));
        let last = *new_ids.last().unwrap();
        self.sel = new_ids;
        self.dirty = true;
        Some(last)
    }

    pub fn undo(&mut self) -> bool {
        self.sel.clear();
        self.dirty = true;
        self.history.undo(&mut self.doc)
    }

    pub fn redo(&mut self) -> bool {
        self.sel.clear();
        self.dirty = true;
        self.history.redo(&mut self.doc)
    }

    pub fn save_svg(&self) -> String {
        let (w, h) = self.canvas;
        ink_io::to_svg(&self.doc, w, h)
    }

    pub fn load_svg(&mut self, src: &str) -> bool {
        match ink_io::from_svg(src) {
            Ok(d) => {
                self.doc = d;
                self.history = History::new(200);
                self.sel.clear();
                self.stroke.clear();
                self.drag = None;
                self.dirty = true;
                true
            }
            Err(_) => false,
        }
    }

    pub fn new_document(&mut self) {
        self.doc = Document::new();
        self.history = History::new(200);
        self.sel.clear();
        self.stroke.clear();
        self.drag = None;
        self.view = Viewport::default();
        self.dirty = true;
    }

    // ---------- 输出 ----------

    pub fn frame(&self) -> String {
        let mut items: Vec<DisplayItem> = Vec::new();
        for l in self.doc.layers.iter().filter(|l| l.visible) {
            for s in l.shapes.iter().filter(|s| s.visible) {
                items.push(DisplayItem::from_shape(s));
            }
        }
        if let Some(p) = &self.preview {
            items.push(DisplayItem::from_shape(p));
        }
        if self.stroke.len() >= 1 && self.tool == Tool::Pencil {
            let sm = if self.stroke.len() > 2 {
                smooth(&self.stroke, 0.7)
            } else {
                self.stroke.clone()
            };
            let outline = stroke_outline(&sm, self.width, 1.8);
            let bb = outline.bounding_box();
            items.push(DisplayItem {
                id: 0,
                d: ink_geom::path_to_d(&outline),
                bbox: bb,
                transform: Affine::IDENTITY,
                fill: Some(Paint::solid(self.color)),
                stroke: None,
                stroke_width: 0.0,
                opacity: 1.0,
                cap: self.paint_cap,
                join: self.paint_join,
                dash: Vec::new(),
            });
        }
        // 钢笔进行中的路径：预览最后一段（含正在拉的控制点）
        let mut pen_pts: Vec<(f64, f64)> = Vec::new();
        if self.tool == Tool::Pen && self.pen.len() >= 2 {
            if let Some(bp) = self.pen_path(false) {
                let bb = bp.bounding_box();
                items.push(DisplayItem {
                    id: 0,
                    d: ink_geom::path_to_d(&bp),
                    bbox: bb,
                    transform: Affine::IDENTITY,
                    fill: None,
                    stroke: Some(Paint::solid(self.color)),
                    stroke_width: self.width.max(0.8),
                    opacity: 0.95,
                    cap: LineCap::Round,
                    join: LineJoin::Round,
                    dash: Vec::new(),
                });
            }
        }
        if self.tool == Tool::Pen {
            for a in &self.pen {
                let (wx, wy) = self.view.to_screen(a.p);
                pen_pts.push((wx, wy));
            }
        }
        let mut nodes = Vec::new();
        if self.tool == Tool::Node {
            if let Some(id) = self.sel_one() {
                if let Some(sh) = self.doc.shape(id) {
                    nodes = sh.world_anchors();
                }
            }
        }
        let p0 = self.view.to_doc(0.0, 0.0);
        let p1 = self.view.to_doc(self.canvas.0, self.canvas.1);
        let view_rect = Rect::new(
            p0.x.min(p1.x),
            p0.y.min(p1.y),
            p0.x.max(p1.x),
            p0.y.max(p1.y),
        );
        let mq = match &self.drag {
            Some(Drag::Marquee { start, cur, .. }) => Some(Rect::new(
                start.x.min(cur.x),
                start.y.min(cur.y),
                start.x.max(cur.x),
                start.y.max(cur.y),
            )),
            _ => None,
        };
        frame_json(
            &items,
            &self.view,
            self.sel_one(),
            &self.sel,
            &nodes,
            self.tool.name(),
            Some(view_rect),
            mq,
            &pen_pts,
        )
    }

    pub fn stats(&self) -> String {
        format!(
            "{{\"shapes\":{},\"undo\":{},\"redo\":{},\"scale\":{:.3},\"sel\":{}}}",
            self.doc.shape_count(),
            self.history.can_undo() as u8,
            self.history.can_redo() as u8,
            self.view.scale,
            self.sel_one().map(|v| v as i64).unwrap_or(-1)
        )
    }

    pub fn anchor_count(&self) -> usize {
        match self.sel_one().and_then(|id| self.doc.shape(id)) {
            Some(s) => s.anchors().len(),
            None => 0,
        }
    }

    /// 把对象平移（键盘微调 / 测试用）
    pub fn nudge_selected(&mut self, dx: f64, dy: f64) -> bool {
        let id = match self.sel_one() {
            Some(i) => i,
            None => return false,
        };
        let before = match self.doc.shape(id) {
            Some(s) => s.clone(),
            None => return false,
        };
        if let Some(s) = self.doc.shape_mut(id) {
            s.transform = s.transform * Affine::translate(Vec2::new(dx, dy));
        }
        let after = self.doc.shape(id).unwrap().clone();
        if let Some((l, i)) = self.doc.locate(id) {
            self.history.push(
                &mut self.doc,
                Command::Replace {
                    layer: l,
                    index: i,
                    before,
                    after,
                },
            );
        }
        self.dirty = true;
        true
    }
}

fn norm_pressure(p: f64, kind: &str) -> f64 {
    if kind == "mouse" || p <= 0.0 {
        0.5
    } else {
        p.clamp(0.01, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw_line(e: &mut Engine) {
        e.set_tool("pencil");
        e.pointer_down(100.0, 100.0, 0.4, "pen", false);
        for i in 1..40 {
            e.pointer_move(100.0 + i as f64 * 4.0, 100.0 + (i as f64 * 0.3).sin() * 20.0, 0.6, "pen");
        }
        e.pointer_up(260.0, 100.0);
    }

    #[test]
    fn pencil_creates_one_shape() {
        let mut e = Engine::new();
        draw_line(&mut e);
        assert_eq!(e.doc.shape_count(), 1);
        assert!(e.selection().is_some());
        let f = e.frame();
        assert!(f.contains("\"items\""));
        assert!(f.contains("\"d\":\"M"));
    }

    #[test]
    fn undo_redo_pencil() {
        let mut e = Engine::new();
        draw_line(&mut e);
        assert!(e.undo());
        assert_eq!(e.doc.shape_count(), 0);
        assert!(e.redo());
        assert_eq!(e.doc.shape_count(), 1);
    }

    #[test]
    fn rect_drag_creates_and_is_selected() {
        let mut e = Engine::new();
        e.set_tool("rect");
        e.pointer_down(50.0, 50.0, 0.5, "pen", false);
        e.pointer_move(150.0, 120.0, 0.5, "pen");
        e.pointer_up(150.0, 120.0);
        assert_eq!(e.doc.shape_count(), 1);
        let s = e.doc.shape(e.selection().unwrap()).unwrap();
        let b = s.bbox();
        assert!((b.width() - 100.0).abs() < 1e-6);
        assert!((b.height() - 70.0).abs() < 1e-6);
    }

    #[test]
    fn select_and_move_commits_replace() {
        let mut e = Engine::new();
        e.set_tool("rect");
        e.pointer_down(0.0, 0.0, 0.5, "pen", false);
        e.pointer_move(100.0, 100.0, 0.5, "pen");
        e.pointer_up(100.0, 100.0);
        let id = e.selection().unwrap();
        e.set_tool("select");
        e.pointer_down(50.0, 50.0, 0.5, "mouse", false);
        e.pointer_move(80.0, 70.0, 0.5, "mouse");
        e.pointer_up(80.0, 70.0);
        let b = e.doc.shape(id).unwrap().bbox();
        assert!((b.x0 - 30.0).abs() < 1e-6);
        assert!(e.undo());
        let b2 = e.doc.shape(id).unwrap().bbox();
        assert!(b2.x0.abs() < 1e-6);
    }

    #[test]
    fn eraser_removes_and_undo_batch() {
        let mut e = Engine::new();
        e.add_shape_at(
            ShapeKind::Rect { w: 40.0, h: 40.0, rx: 0.0 },
            Affine::translate((100.0, 100.0)),
        );
        e.add_shape_at(
            ShapeKind::Rect { w: 40.0, h: 40.0, rx: 0.0 },
            Affine::translate((160.0, 100.0)),
        );
        assert_eq!(e.doc.shape_count(), 2);
        e.set_tool("eraser");
        e.set_width(8.0);
        e.pointer_down(120.0, 120.0, 0.5, "pen", false);
        e.pointer_up(120.0, 120.0);
        assert_eq!(e.doc.shape_count(), 1);
        assert!(e.undo());
        assert_eq!(e.doc.shape_count(), 2);
    }

    #[test]
    fn svg_roundtrip_through_engine() {
        let mut e = Engine::new();
        draw_line(&mut e);
        let svg = e.save_svg();
        assert!(svg.contains("<path"));
        let mut e2 = Engine::new();
        assert!(e2.load_svg(&svg));
        assert_eq!(e2.doc.shape_count(), 1);
    }

    #[test]
    fn zoom_keeps_point_under_cursor() {
        let mut e = Engine::new();
        let before = e.view.to_doc(300.0, 400.0);
        e.view.zoom_at(2.0, 300.0, 400.0);
        let after = e.view.to_doc(300.0, 400.0);
        assert!((before.x - after.x).abs() < 1e-6);
    }

    #[test]
    fn layer_crud_and_undo() {
        let mut e = Engine::new();
        assert_eq!(e.doc.layers.len(), 1);
        let idx = e.add_layer();
        assert_eq!(idx, 1);
        assert_eq!(e.doc.layers.len(), 2);
        assert_eq!(e.doc.active, 1);
        assert!(e.delete_layer(1));
        assert_eq!(e.doc.layers.len(), 1);
        assert!(e.undo());
        assert_eq!(e.doc.layers.len(), 2);
    }

    #[test]
    fn new_shapes_go_into_active_layer() {
        let mut e = Engine::new();
        e.add_layer();
        e.add_shape_at(
            ShapeKind::Rect { w: 10.0, h: 10.0, rx: 0.0 },
            Affine::IDENTITY,
        );
        assert_eq!(e.doc.layers[0].shapes.len(), 0);
        assert_eq!(e.doc.layers[1].shapes.len(), 1);
    }

    #[test]
    fn raise_lower_changes_order() {
        let mut e = Engine::new();
        let a = e.add_shape_at(ShapeKind::Rect { w: 100.0, h: 100.0, rx: 0.0 }, Affine::IDENTITY);
        let b = e.add_shape_at(ShapeKind::Rect { w: 100.0, h: 100.0, rx: 0.0 }, Affine::IDENTITY);
        assert_eq!(e.doc.layers[0].shapes[0].id, a);
        assert_eq!(e.doc.layers[0].shapes[1].id, b);
        e.select_id(a);
        assert!(e.raise_selected());
        assert_eq!(e.doc.layers[0].shapes[1].id, a);
        assert!(e.undo());
        assert_eq!(e.doc.layers[0].shapes[0].id, a);
    }

    #[test]
    fn hidden_layer_not_drawn() {
        let mut e = Engine::new();
        e.add_shape_at(ShapeKind::Rect { w: 50.0, h: 50.0, rx: 0.0 }, Affine::IDENTITY);
        let with = e.frame().matches("\"d\":").count();
        assert!(e.toggle_layer(0));
        let without = e.frame().matches("\"d\":").count();
        assert_eq!(with, 1);
        assert_eq!(without, 0);
    }

    #[test]
    fn offscreen_shapes_are_culled() {
        let mut e = Engine::new();
        e.set_canvas(200.0, 200.0);
        e.add_shape_at(ShapeKind::Rect { w: 50.0, h: 50.0, rx: 0.0 }, Affine::IDENTITY);
        e.add_shape_at(
            ShapeKind::Rect { w: 50.0, h: 50.0, rx: 0.0 },
            Affine::translate((100000.0, 100000.0)),
        );
        let n = e.frame().matches("\"d\":").count();
        assert_eq!(n, 1);
    }

    #[test]
    fn fit_view_centers_content() {
        let mut e = Engine::new();
        e.set_canvas(400.0, 400.0);
        e.add_shape_at(
            ShapeKind::Rect { w: 100.0, h: 100.0, rx: 0.0 },
            Affine::translate((1000.0, 1000.0)),
        );
        e.fit_view();
        let c = e.view.to_screen(Point::new(1050.0, 1050.0));
        assert!((c.0 - 200.0).abs() < 1.0, "居中失败 x={}", c.0);
        assert!((c.1 - 200.0).abs() < 1.0, "居中失败 y={}", c.1);
    }

    #[test]
    fn gradient_mode_applies_to_new_shape() {
        let mut e = Engine::new();
        e.set_fill_mode(1);
        e.add_shape_at(ShapeKind::Rect { w: 40.0, h: 20.0, rx: 0.0 }, Affine::IDENTITY);
        let sh = &e.doc.layers[0].shapes[0];
        assert!(matches!(sh.style.fill, Some(Paint::LinearB { .. })), "应是线性渐变");
        let frame = e.frame();
        assert!(frame.contains("\"k\":\"l\""), "显示列表没带渐变: {}", &frame[..200.min(frame.len())]);
    }

    #[test]
    fn transform_scale_then_undo_once() {
        let mut e = Engine::new();
        let id = e.add_shape_at(ShapeKind::Rect { w: 100.0, h: 100.0, rx: 0.0 }, Affine::IDENTITY);
        e.select_id(id);
        let depth0 = e.history.depth();
        assert!(e.xform_begin());
        e.xform_scale(0.0, 0.0, 1.2, 1.2);
        e.xform_scale(0.0, 0.0, 1.2, 1.2);
        assert!(e.xform_end());
        assert_eq!(e.history.depth(), depth0 + 1, "两次拖动也只该加一条记录");
        let b = e.doc.shape(id).unwrap().bbox();
        assert!((b.width() - 144.0).abs() < 0.5, "缩放后宽 {} 应为 144", b.width());
        assert!(e.undo());
        let b2 = e.doc.shape(id).unwrap().bbox();
        assert!((b2.width() - 100.0).abs() < 0.5, "撤销应回 100，实际 {}", b2.width());
        assert_eq!(e.history.depth(), depth0, "撤销后回到拖动前的深度");
    }

    #[test]
    fn marquee_selects_multiple_and_moves_together() {
        let mut e = Engine::new();
        let a = e.add_shape_at(ShapeKind::Rect { w: 40.0, h: 40.0, rx: 0.0 }, Affine::translate((0.0, 0.0)));
        let b = e.add_shape_at(ShapeKind::Rect { w: 40.0, h: 40.0, rx: 0.0 }, Affine::translate((80.0, 0.0)));
        e.set_tool("select");
        // 从空处拖出一个覆盖两者的框
        e.pointer_down(-20.0, -20.0, 0.5, "pen", false);
        e.pointer_move(140.0, 60.0, 0.5, "pen");
        e.pointer_up(140.0, 60.0);
        assert_eq!(e.sel.len(), 2, "框选应命中两个对象，实际 {}", e.sel.len());
        // 抓住其中一个整体拖动
        let depth0 = e.history.depth();
        e.pointer_down(20.0, 20.0, 0.5, "pen", false);
        e.pointer_move(40.0, 30.0, 0.5, "pen");
        e.pointer_up(40.0, 30.0);
        assert!((e.doc.shape(a).unwrap().bbox().x0 - 20.0).abs() < 1e-6);
        assert!((e.doc.shape(b).unwrap().bbox().x0 - 100.0).abs() < 1e-6);
        assert_eq!(e.history.depth(), depth0 + 1, "整批拖动只该一条撤销");
        assert!(e.undo());
        assert!((e.doc.shape(a).unwrap().bbox().x0).abs() < 1e-6);
        assert!((e.doc.shape(b).unwrap().bbox().x0 - 80.0).abs() < 1e-6);
    }

    #[test]
    fn shift_click_toggles_and_delete_is_batched() {
        let mut e = Engine::new();
        let a = e.add_shape_at(ShapeKind::Rect { w: 40.0, h: 40.0, rx: 0.0 }, Affine::translate((0.0, 0.0)));
        let b = e.add_shape_at(ShapeKind::Rect { w: 40.0, h: 40.0, rx: 0.0 }, Affine::translate((80.0, 0.0)));
        e.set_tool("select");
        e.pointer_down(20.0, 20.0, 0.5, "pen", false);
        e.pointer_up(20.0, 20.0);
        assert_eq!(e.sel, vec![a]);
        e.pointer_down(100.0, 20.0, 0.5, "pen", true);
        e.pointer_up(100.0, 20.0);
        assert_eq!(e.sel.len(), 2, "加选后应有两个");
        assert!(e.delete_selected());
        assert_eq!(e.doc.shape_count(), 0);
        assert!(e.undo());
        assert_eq!(e.doc.shape_count(), 2, "一次撤销应恢复两个");
        let _ = b;
    }

    #[test]
    fn select_all_and_duplicate_batch() {
        let mut e = Engine::new();
        e.add_shape_at(ShapeKind::Rect { w: 40.0, h: 40.0, rx: 0.0 }, Affine::translate((0.0, 0.0)));
        e.add_shape_at(ShapeKind::Ellipse { rx: 20.0, ry: 20.0 }, Affine::translate((100.0, 0.0)));
        e.select_all();
        assert_eq!(e.sel.len(), 2);
        assert!(e.duplicate_selected(10.0, 10.0).is_some());
        assert_eq!(e.doc.shape_count(), 4);
        assert_eq!(e.sel.len(), 2, "再制后应选中新的一批");
        assert!(e.undo());
        assert_eq!(e.doc.shape_count(), 2);
    }

    #[test]
    fn dash_and_stroke_to_path() {
        let mut e = Engine::new();
        let id = e.add_shape_at(ShapeKind::Rect { w: 60.0, h: 40.0, rx: 0.0 }, Affine::IDENTITY);
        e.select_id(id);
        {
            let sh = e.doc.shape_mut(id).unwrap();
            sh.style.stroke = Some(Paint::solid(Color::rgb(0, 0, 0)));
            sh.style.stroke_width = 6.0;
        }
        assert_eq!(e.set_dash(1), 1);
        assert_eq!(e.doc.shape(id).unwrap().style.dash, vec![10.0, 6.0]);
        let frame = e.frame();
        assert!(frame.contains("\"dash\":[10,6]"), "帧里应带虚线");
        let svg = e.save_svg();
        assert!(svg.contains("stroke-dasharray=\"10,6\""), "SVG 应写虚线");
        e.set_cap(0);
        assert_eq!(e.doc.shape(id).unwrap().style.cap, LineCap::Butt);
        // 描边转路径
        let n0 = e.doc.shape(id).unwrap().kind.clone();
        assert_eq!(e.stroke_to_path(), 1);
        let after = e.doc.shape(id).unwrap();
        assert!(matches!(after.kind, ShapeKind::Path(_)), "应变成路径");
        assert!(after.style.stroke.is_none(), "描边应被吃掉");
        assert!(after.style.fill.is_some());
        assert!(e.undo(), "一次撤销回到矩形");
        assert!(matches!(e.doc.shape(id).unwrap().kind, ShapeKind::Rect { .. }));
        let _ = n0;
    }

    #[test]
    fn pen_makes_cubic_path_and_closes() {
        let mut e = Engine::new();
        e.set_tool("pen");
        e.pointer_down(0.0, 0.0, 0.5, "pen", false);
        e.pointer_move(20.0, 0.0, 0.5, "pen"); // 拉出控制点
        e.pointer_up(20.0, 0.0);
        e.pointer_down(100.0, 60.0, 0.5, "pen", false);
        e.pointer_up(100.0, 60.0);
        e.pointer_down(40.0, 120.0, 0.5, "pen", false);
        e.pointer_up(40.0, 120.0);
        assert!(e.pen_active(), "三点后应处于绘制中");
        let f = e.frame();
        assert!(f.contains("\"pa\":["), "帧里应带锚点");
        assert!(e.commit_pen(false).is_some(), "应落成开放路径");
        assert_eq!(e.doc.shape_count(), 1);
        let svg = e.save_svg();
        assert!(svg.contains(" C ") || svg.contains("C"), "应含三次贝塞尔段：{svg}");
        assert!(svg.contains("stroke="), "开放路径应有描边");

        // 闭合：第三点后点回起点附近
        let mut e2 = Engine::new();
        e2.set_tool("pen");
        e2.pointer_down(0.0, 0.0, 0.5, "pen", false);
        e2.pointer_up(0.0, 0.0);
        e2.pointer_down(80.0, 0.0, 0.5, "pen", false);
        e2.pointer_up(80.0, 0.0);
        e2.pointer_down(40.0, 70.0, 0.5, "pen", false);
        e2.pointer_up(40.0, 70.0);
        e2.pointer_down(2.0, 2.0, 0.5, "pen", false); // 回落首锚点
        e2.pointer_up(2.0, 2.0);
        assert_eq!(e2.doc.shape_count(), 1, "闭合后应落成一个对象");
        assert!(!e2.pen_active(), "闭合后不应还留在绘制中");
        assert!(e2.save_svg().contains("fill=\""), "闭合路径应有填充");
    }

    #[test]
    fn hand_tool_pans_view() {
        let mut e = Engine::new();
        e.set_tool("hand");
        let (tx0, ty0) = (e.view.tx, e.view.ty);
        e.pointer_down(100.0, 100.0, 0.5, "pen", false);
        e.pointer_move(160.0, 140.0, 0.5, "pen");
        e.pointer_up(160.0, 140.0);
        assert!((e.view.tx - tx0 - 60.0).abs() < 1e-6, "tx {} -> {}", tx0, e.view.tx);
        assert!((e.view.ty - ty0 - 40.0).abs() < 1e-6);
        assert_eq!(e.doc.shape_count(), 0, "抓手不该改文档");
    }

    #[test]
    fn transform_rotate_90() {
        let mut e = Engine::new();
        let id = e.add_shape_at(ShapeKind::Rect { w: 100.0, h: 20.0, rx: 0.0 }, Affine::IDENTITY);
        e.select_id(id);
        e.xform_begin();
        e.xform_rotate(0.0, 0.0, 90.0);
        e.xform_end();
        let b = e.doc.shape(id).unwrap().bbox();
        assert!((b.width() - 20.0).abs() < 0.5, "转 90° 后宽 {} 应为 20", b.width());
        assert!((b.height() - 100.0).abs() < 0.5, "转 90° 后高 {} 应为 100", b.height());
    }

    #[test]
    fn duplicate_offsets_and_undo() {
        let mut e = Engine::new();
        let id = e.add_shape_at(ShapeKind::Rect { w: 30.0, h: 30.0, rx: 0.0 }, Affine::IDENTITY);
        e.select_id(id);
        let nid = e.duplicate_selected(10.0, 12.0).expect("应能再制");
        assert_ne!(nid, id);
        assert_eq!(e.doc.layers[0].shapes.len(), 2);
        assert_eq!(e.sel_one(), Some(nid));
        let b = e.doc.shape(nid).unwrap().bbox();
        assert!((b.x0 - 10.0).abs() < 0.01 && (b.y0 - 12.0).abs() < 0.01);
        assert!(e.undo());
        assert_eq!(e.doc.layers[0].shapes.len(), 1);
    }
}
