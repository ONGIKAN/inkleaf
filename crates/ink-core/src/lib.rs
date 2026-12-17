//! ink-core：文档模型（单一对象图）、样式、视口、显示列表。
//! 对应 Inkscape 的 src/object + src/display 的语义边界，不做双树镜像。

use ink_geom::{num, path_to_d, Affine, BezPath, PathEl, Point, Rect, Shape as _, Vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: f64,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 1.0 }
    }
    pub fn hex(&self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r, self.g, self.b)
    }
    pub fn css(&self) -> String {
        if self.a >= 0.999 {
            self.hex()
        } else {
            format!("rgba({},{},{},{:.3})", self.r, self.g, self.b, self.a)
        }
    }
    /// 解析 #rgb / #rrggbb / #rrggbbaa
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim().trim_start_matches('#');
        let hex = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
        match s.len() {
            3 => {
                let r = u8::from_str_radix(&s[0..1], 16).ok()? * 17;
                let g = u8::from_str_radix(&s[1..2], 16).ok()? * 17;
                let b = u8::from_str_radix(&s[2..3], 16).ok()? * 17;
                Some(Color::rgb(r, g, b))
            }
            6 => Some(Color::rgb(hex(0)?, hex(2)?, hex(4)?)),
            8 => Some(Color {
                r: hex(0)?,
                g: hex(2)?,
                b: hex(4)?,
                a: hex(6)? as f64 / 255.0,
            }),
            _ => None,
        }
    }
}


/// 填充/描边颜料。渐变坐标用「对象包围盒归一化坐标」（0..1），
/// 与 SVG 的 objectBoundingBox 一致，缩放对象时渐变自动跟随。
#[derive(Clone, Debug)]
pub enum Paint {
    Solid(Color),
    LinearB {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        stops: Vec<(f64, Color)>,
    },
    RadialB {
        cx: f64,
        cy: f64,
        r: f64,
        stops: Vec<(f64, Color)>,
    },
}

impl Paint {
    pub fn solid(c: Color) -> Paint {
        Paint::Solid(c)
    }

    pub fn as_solid(&self) -> Option<Color> {
        match self {
            Paint::Solid(c) => Some(*c),
            _ => None,
        }
    }

    /// 显示列表用的 JSON：纯色是 CSS 字符串，渐变是一个对象。
    pub fn json(&self) -> String {
        match self {
            Paint::Solid(c) => format!("\"{}\"", c.css()),
            Paint::LinearB {
                x1,
                y1,
                x2,
                y2,
                stops,
            } => format!(
                "{{\"k\":\"l\",\"x1\":{},\"y1\":{},\"x2\":{},\"y2\":{},\"s\":{}}}",
                num(*x1),
                num(*y1),
                num(*x2),
                num(*y2),
                stops_json(stops)
            ),
            Paint::RadialB { cx, cy, r, stops } => format!(
                "{{\"k\":\"r\",\"cx\":{},\"cy\":{},\"r\":{},\"s\":{}}}",
                num(*cx),
                num(*cy),
                num(*r),
                stops_json(stops)
            ),
        }
    }
}

fn stops_json(stops: &[(f64, Color)]) -> String {
    let mut s = String::from("[");
    for (i, (o, c)) in stops.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!("[{},\"{}\",{}]", num(*o), c.hex(), num(c.a)));
    }
    s.push(']');
    s
}

/// 线性渐变（左→右），当前色到同色透明
pub fn linear_fade(c: Color, reverse: bool) -> Paint {
    let mut stops = vec![(0.0, c), (1.0, Color { a: 0.0, ..c })];
    if reverse {
        stops.reverse();
        stops[0].0 = 0.0;
        stops[1].0 = 1.0;
    }
    Paint::LinearB {
        x1: 0.0,
        y1: 0.0,
        x2: 1.0,
        y2: 0.0,
        stops,
    }
}

pub fn radial_fade(c: Color, reverse: bool) -> Paint {
    let mut stops = vec![(0.0, c), (1.0, Color { a: 0.0, ..c })];
    if reverse {
        stops.reverse();
        stops[0].0 = 0.0;
        stops[1].0 = 1.0;
    }
    Paint::RadialB {
        cx: 0.5,
        cy: 0.5,
        r: 0.5,
        stops,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineCap {
    Butt,
    Round,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineJoin {
    Miter,
    Round,
    Bevel,
}

impl LineCap {
    pub fn svg(&self) -> &'static str {
        match self {
            LineCap::Butt => "butt",
            LineCap::Round => "round",
            LineCap::Square => "square",
        }
    }
    pub fn from_svg(v: &str) -> LineCap {
        match v {
            "butt" => LineCap::Butt,
            "square" => LineCap::Square,
            _ => LineCap::Round,
        }
    }
}

impl LineJoin {
    pub fn svg(&self) -> &'static str {
        match self {
            LineJoin::Miter => "miter",
            LineJoin::Round => "round",
            LineJoin::Bevel => "bevel",
        }
    }
    pub fn from_svg(v: &str) -> LineJoin {
        match v {
            "miter" => LineJoin::Miter,
            "bevel" => LineJoin::Bevel,
            _ => LineJoin::Round,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Style {
    pub fill: Option<Paint>,
    pub stroke: Option<Paint>,
    pub stroke_width: f64,
    pub opacity: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    /// 虚线模式（文档单位），空表示实线
    pub dash: Vec<f64>,
}

impl Shape {
    /// 几何轮廓采样（对象本地坐标），用于描边转路径、布尔运算等。
    pub fn contour(&self, steps: usize) -> Vec<Point> {
        let n = steps.max(6);
        let mut out: Vec<Point> = Vec::new();
        match &self.kind {
            ShapeKind::Rect { w, h, .. } => {
                out.push(Point::new(0.0, 0.0));
                out.push(Point::new(*w, 0.0));
                out.push(Point::new(*w, *h));
                out.push(Point::new(0.0, *h));
                out.push(Point::new(0.0, 0.0));
            }
            ShapeKind::Ellipse { rx, ry } => {
                for i in 0..=n {
                    let a = i as f64 / n as f64 * std::f64::consts::TAU;
                    out.push(Point::new(rx * a.cos(), ry * a.sin()));
                }
            }
            ShapeKind::Path(p) => {
                let mut cur = Point::new(0.0, 0.0);
                let mut start = cur;
                for el in p.elements() {
                    match *el {
                        PathEl::MoveTo(pt) => {
                            cur = pt;
                            start = pt;
                            out.push(pt);
                        }
                        PathEl::LineTo(pt) => {
                            out.push(pt);
                            cur = pt;
                        }
                        PathEl::QuadTo(c, pt) => {
                            for i in 1..=8 {
                                let t = i as f64 / 8.0;
                                let mt = 1.0 - t;
                                let x = mt * mt * cur.x + 2.0 * mt * t * c.x + t * t * pt.x;
                                let y = mt * mt * cur.y + 2.0 * mt * t * c.y + t * t * pt.y;
                                out.push(Point::new(x, y));
                            }
                            cur = pt;
                        }
                        PathEl::CurveTo(c1, c2, pt) => {
                            for i in 1..=12 {
                                let t = i as f64 / 12.0;
                                let mt = 1.0 - t;
                                let a = mt * mt * mt;
                                let b = 3.0 * mt * mt * t;
                                let c3 = 3.0 * mt * t * t;
                                let d = t * t * t;
                                out.push(Point::new(
                                    a * cur.x + b * c1.x + c3 * c2.x + d * pt.x,
                                    a * cur.y + b * c1.y + c3 * c2.y + d * pt.y,
                                ));
                            }
                            cur = pt;
                        }
                        PathEl::ClosePath => {
                            out.push(start);
                            cur = start;
                        }
                    }
                }
            }
        }
        out
    }
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fill: Some(Paint::solid(Color::rgb(30, 30, 34))),
            stroke: None,
            stroke_width: 1.0,
            opacity: 1.0,
            cap: LineCap::Round,
            join: LineJoin::Round,
            dash: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum ShapeKind {
    Path(BezPath),
    Rect { w: f64, h: f64, rx: f64 },
    Ellipse { rx: f64, ry: f64 },
}

#[derive(Clone, Debug)]
pub struct Shape {
    pub id: u64,
    pub kind: ShapeKind,
    pub transform: Affine,
    pub style: Style,
    pub name: String,
    pub visible: bool,
}

impl Shape {
    pub fn local_bbox(&self) -> Rect {
        match &self.kind {
            ShapeKind::Path(p) => p.bounding_box(),
            ShapeKind::Rect { w, h, .. } => Rect::new(0.0, 0.0, *w, *h),
            ShapeKind::Ellipse { rx, ry } => Rect::new(-*rx, -*ry, *rx, *ry),
        }
    }

    /// 世界（文档）坐标包围盒。
    pub fn bbox(&self) -> Rect {
        let r = self.local_bbox();
        let mut out: Option<Rect> = None;
        for (x, y) in [
            (r.x0, r.y0),
            (r.x1, r.y0),
            (r.x1, r.y1),
            (r.x0, r.y1),
        ] {
            let p = self.transform * Point::new(x, y);
            out = Some(match out {
                None => Rect::new(p.x, p.y, p.x, p.y),
                Some(b) => b.union_pt(p),
            });
        }
        out.unwrap_or(r)
    }

    pub fn d(&self) -> String {
        match &self.kind {
            ShapeKind::Path(p) => path_to_d(p),
            ShapeKind::Rect { w, h, rx } => {
                let r = rx.min(w * 0.5).min(h * 0.5).max(0.0);
                if r <= 0.001 {
                    format!("M0 0L{} 0L{} {}L0 {}Z", num(*w), num(*w), num(*h), num(*h))
                } else {
                    let mut s = String::new();
                    s.push('M');
                    s.push_str(&num(r));
                    s.push_str(" 0L");
                    s.push_str(&num(w - r));
                    s.push_str(" 0Q");
                    s.push_str(&num(*w));
                    s.push_str(" 0 ");
                    s.push_str(&num(*w));
                    s.push(' ');
                    s.push_str(&num(r));
                    s.push_str("L");
                    s.push_str(&num(*w));
                    s.push(' ');
                    s.push_str(&num(h - r));
                    s.push_str("Q");
                    s.push_str(&num(*w));
                    s.push(' ');
                    s.push_str(&num(*h));
                    s.push(' ');
                    s.push_str(&num(w - r));
                    s.push(' ');
                    s.push_str(&num(*h));
                    s.push_str("L");
                    s.push_str(&num(r));
                    s.push(' ');
                    s.push_str(&num(*h));
                    s.push_str("Q0 ");
                    s.push_str(&num(*h));
                    s.push_str(" 0 ");
                    s.push_str(&num(h - r));
                    s.push_str("L0 ");
                    s.push_str(&num(r));
                    s.push_str("Q0 0 ");
                    s.push_str(&num(r));
                    s.push_str(" 0Z");
                    s
                }
            }
            ShapeKind::Ellipse { rx, ry } => format!(
                "M{} 0A{} {} 0 1 0 {} 0A{} {} 0 1 0 {} 0Z",
                num(*rx),
                num(*rx),
                num(*ry),
                num(-*rx),
                num(*rx),
                num(*ry),
                num(*rx)
            ),
        }
    }

    /// 参与节点编辑的点（本地坐标）：只对 Path 暴露锚点。
    pub fn anchors(&self) -> Vec<Point> {
        let mut out = Vec::new();
        if let ShapeKind::Path(p) = &self.kind {
            for el in p.elements() {
                match el {
                    PathEl::MoveTo(pt) | PathEl::LineTo(pt) => out.push(*pt),
                    PathEl::QuadTo(_, pt) | PathEl::CurveTo(_, _, pt) => out.push(*pt),
                    PathEl::ClosePath => {}
                }
            }
        }
        out
    }

    pub fn world_anchors(&self) -> Vec<(f64, f64)> {
        self.anchors()
            .into_iter()
            .map(|p| {
                let q = self.transform * p;
                (q.x, q.y)
            })
            .collect()
    }

    /// 拖动第 idx 个锚点，连带其入控制点一起走，保持切线方向。
    pub fn move_anchor(&mut self, idx: usize, delta: Vec2) {
        if let ShapeKind::Path(p) = &mut self.kind {
            let mut out = BezPath::new();
            let mut i = 0usize;
            let mut last_ctrl: Option<Point> = None;
            for el in p.elements() {
                match *el {
                    PathEl::MoveTo(pt) => {
                        if i == idx {
                            out.move_to(pt + delta);
                        } else {
                            out.move_to(pt);
                        }
                        i += 1;
                        last_ctrl = None;
                    }
                    PathEl::LineTo(pt) => {
                        if i == idx {
                            out.line_to(pt + delta);
                        } else {
                            out.line_to(pt);
                        }
                        i += 1;
                        last_ctrl = None;
                    }
                    PathEl::QuadTo(c, pt) => {
                        let c = if i == idx { c + delta } else { c };
                        let pt2 = if i == idx { pt + delta } else { pt };
                        out.quad_to(c, pt2);
                        i += 1;
                        last_ctrl = Some(c);
                    }
                    PathEl::CurveTo(c1, c2, pt) => {
                        let c1 = if let Some(pc) = last_ctrl {
                            if i == idx {
                                pc + delta * 0.5
                            } else {
                                pc
                            }
                        } else {
                            c1
                        };
                        let c2 = if i == idx { c2 + delta } else { c2 };
                        let pt2 = if i == idx { pt + delta } else { pt };
                        out.curve_to(c1, c2, pt2);
                        i += 1;
                        last_ctrl = Some(c2);
                    }
                    PathEl::ClosePath => out.close_path(),
                }
            }
            *p = out;
        } else {
            // 非路径对象：整体平移，保证拖得动
            self.transform *= Affine::translate(delta);
        }
    }
}

#[derive(Clone, Debug)]
pub struct Layer {
    pub id: u64,
    pub name: String,
    pub shapes: Vec<Shape>,
    pub visible: bool,
}

#[derive(Clone, Debug)]
pub struct Document {
    pub layers: Vec<Layer>,
    pub active: usize,
    next_id: u64,
}

impl Default for Document {
    fn default() -> Self {
        Self::new()
    }
}

impl Document {
    pub fn new() -> Self {
        Self {
            layers: vec![Layer {
                id: 1,
                name: "图层 1".to_string(),
                shapes: Vec::new(),
                visible: true,
            }],
            active: 0,
            next_id: 2,
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add_shape(&mut self, kind: ShapeKind, transform: Affine, style: Style) -> u64 {
        let id = self.alloc_id();
        let shape = Shape {
            id,
            kind,
            transform,
            style,
            name: String::new(),
            visible: true,
        };
        let li = self.active.min(self.layers.len() - 1);
        self.layers[li].shapes.push(shape);
        id
    }

    pub fn push_shape(&mut self, layer: usize, shape: Shape) {
        if let Some(l) = self.layers.get_mut(layer) {
            l.shapes.push(shape);
        }
    }

    pub fn shape(&self, id: u64) -> Option<&Shape> {
        self.layers.iter().flat_map(|l| l.shapes.iter()).find(|s| s.id == id)
    }

    pub fn shape_mut(&mut self, id: u64) -> Option<&mut Shape> {
        self.layers
            .iter_mut()
            .flat_map(|l| l.shapes.iter_mut())
            .find(|s| s.id == id)
    }

    pub fn locate(&self, id: u64) -> Option<(usize, usize)> {
        for (li, l) in self.layers.iter().enumerate() {
            if let Some(si) = l.shapes.iter().position(|s| s.id == id) {
                return Some((li, si));
            }
        }
        None
    }

    pub fn remove_shape(&mut self, id: u64) -> Option<(usize, usize, Shape)> {
        let (li, si) = self.locate(id)?;
        let s = self.layers[li].shapes.remove(si);
        Some((li, si, s))
    }

    pub fn insert_shape(&mut self, layer: usize, index: usize, shape: Shape) {
        if let Some(l) = self.layers.get_mut(layer) {
            let i = index.min(l.shapes.len());
            l.shapes.insert(i, shape);
        }
    }

    pub fn layer_index(&self, layer_id: u64) -> Option<usize> {
        self.layers.iter().position(|l| l.id == layer_id)
    }

    pub fn add_layer_at(&mut self, index: usize, name: &str) -> usize {
        let id = self.alloc_id();
        let i = index.min(self.layers.len());
        self.layers.insert(
            i,
            Layer {
                id,
                name: name.to_string(),
                shapes: Vec::new(),
                visible: true,
            },
        );
        i
    }

    /// 上移一层（在同图层内往后挪，即更靠上）
    pub fn raise(&mut self, id: u64) -> bool {
        if let Some((li, si)) = self.locate(id) {
            let len = self.layers[li].shapes.len();
            if si + 1 < len {
                let s = self.layers[li].shapes.remove(si);
                self.layers[li].shapes.insert(si + 1, s);
                return true;
            }
        }
        false
    }

    /// 下移一层
    pub fn lower(&mut self, id: u64) -> bool {
        if let Some((li, si)) = self.locate(id) {
            if si > 0 {
                let s = self.layers[li].shapes.remove(si);
                self.layers[li].shapes.insert(si - 1, s);
                return true;
            }
        }
        false
    }

    pub fn content_bbox(&self) -> Option<Rect> {
        let mut out: Option<Rect> = None;
        for l in self.layers.iter().filter(|l| l.visible) {
            for s in l.shapes.iter().filter(|s| s.visible) {
                let b = s.bbox();
                out = Some(match out {
                    None => b,
                    Some(x) => x.union(b),
                });
            }
        }
        out
    }

    pub fn shape_count(&self) -> usize {
        self.layers.iter().map(|l| l.shapes.len()).sum()
    }

    /// 顶层命中：返回 id 最大的（最上面）那个。
    pub fn topmost_at(&self, p: Point, pad: f64) -> Option<u64> {
        let mut hit = None;
        for l in self.layers.iter().filter(|l| l.visible) {
            for s in l.shapes.iter().filter(|s| s.visible) {
                let b = s.bbox().inflate(pad, pad);
                if b.contains(p) {
                    hit = Some(s.id);
                }
            }
        }
        hit
    }

    pub fn erase_at(&mut self, p: Point, r: f64) -> Vec<u64> {
        let mut removed = Vec::new();
        let circle = Rect::new(p.x - r, p.y - r, p.x + r, p.y + r);
        for l in self.layers.iter_mut() {
            let before = l.shapes.len();
            l.shapes.retain(|s| {
                let i = s.bbox().intersect(circle);
                !(i.width() > 0.0 && i.height() > 0.0)
            });
            if l.shapes.len() != before {
                removed.push(0);
            }
        }
        removed
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Viewport {
    pub scale: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Default for Viewport {
    fn default() -> Self {
        Self {
            scale: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }
}

impl Viewport {
    pub fn to_screen(&self, p: Point) -> (f64, f64) {
        (p.x * self.scale + self.tx, p.y * self.scale + self.ty)
    }
    pub fn to_doc(&self, x: f64, y: f64) -> Point {
        Point::new((x - self.tx) / self.scale, (y - self.ty) / self.scale)
    }
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.tx += dx;
        self.ty += dy;
    }
    pub fn zoom_at(&mut self, factor: f64, sx: f64, sy: f64) {
        let ns = (self.scale * factor).clamp(0.05, 40.0);
        let k = ns / self.scale;
        self.tx = sx - (sx - self.tx) * k;
        self.ty = sy - (sy - self.ty) * k;
        self.scale = ns;
    }
}

/// 渲染指令：一套中立描述，前端/原生后端都能消费。
#[derive(Clone, Debug)]
pub struct DisplayItem {
    pub id: u64,
    pub d: String,
    pub bbox: Rect,
    pub transform: Affine,
    pub fill: Option<Paint>,
    pub stroke: Option<Paint>,
    pub stroke_width: f64,
    pub opacity: f64,
    pub cap: LineCap,
    pub join: LineJoin,
    pub dash: Vec<f64>,
}

impl DisplayItem {
    pub fn from_shape(s: &Shape) -> Self {
        Self {
            id: s.id,
            d: s.d(),
            bbox: s.bbox(),
            transform: s.transform,
            fill: s.style.fill.clone(),
            stroke: s.style.stroke.clone(),
            stroke_width: s.style.stroke_width,
            opacity: s.style.opacity,
            cap: s.style.cap,
            join: s.style.join,
            dash: s.style.dash.clone(),
        }
    }
}

fn paint_json(p: &Option<Paint>) -> String {
    match p {
        None => "null".to_string(),
        Some(p) => p.json(),
    }
}

/// 一帧的完整状态，交给前端绘制。
pub fn frame_json(
    items: &[DisplayItem],
    view: &Viewport,
    sel: Option<u64>,
    sels: &[u64],
    nodes: &[(f64, f64)],
    tool: &str,
    cull: Option<Rect>,
    marquee: Option<Rect>,
    pen_pts: &[(f64, f64)],
) -> String {
    let mut s = String::with_capacity(256 + items.len() * 128);
    s.push_str("{\"view\":{\"s\":");
    s.push_str(&format!("{:.6}", view.scale));
    s.push_str(",\"tx\":");
    s.push_str(&format!("{:.3}", view.tx));
    s.push_str(",\"ty\":");
    s.push_str(&format!("{:.3}", view.ty));
    s.push_str("},\"tool\":\"");
    s.push_str(tool);
    s.push_str("\",\"items\":[");
    let mut emitted = 0usize;
    for it in items.iter() {
        if let Some(r) = cull {
            // 留 1px 余量，避免细线与视口边缘擦边被裁掉
            let b = it.bbox.inflate(1.0, 1.0);
            if b.x1 < r.x0 || b.x0 > r.x1 || b.y1 < r.y0 || b.y0 > r.y1 {
                continue;
            }
        }
        if emitted > 0 {
            s.push(',');
        }
        emitted += 1;
        let t = it.transform.as_coeffs();
        s.push_str(&format!(
            "{{\"id\":{},\"d\":\"{}\",\"bb\":[{},{},{},{}],\"t\":[{},{},{},{},{},{}],\"fill\":{},\"stroke\":{},\"w\":{},\"o\":{}}}",
            it.id,
            it.d.replace('"', ""),
            num(it.bbox.x0),
            num(it.bbox.y0),
            num(it.bbox.x1),
            num(it.bbox.y1),
            num(t[0]),
            num(t[1]),
            num(t[2]),
            num(t[3]),
            num(t[4]),
            num(t[5]),
            paint_json(&it.fill),
            paint_json(&it.stroke),
            num(it.stroke_width),
            num(it.opacity)
        ));
        // 描边样式：cap / join / dash
        s.pop();
        s.push_str(&format!(
            ",\"cap\":\"{}\",\"join\":\"{}\",\"dash\":[",
            it.cap.svg(),
            it.join.svg()
        ));
        for (i, d) in it.dash.iter().enumerate() {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&num(*d));
        }
        s.push_str("]}");
    }
    s.push_str("],\"sel\":");
    match sel {
        Some(id) => s.push_str(&id.to_string()),
        None => s.push_str("null"),
    }
    s.push_str(",\"sels\":[");
    for (i, id) in sels.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&id.to_string());
    }
    s.push(']');
    s.push_str(",\"nodes\":[");
    for (i, (x, y)) in nodes.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!("[{},{}]", num(*x), num(*y)));
    }
    s.push_str("],\"mq\":");
    match marquee {
        Some(r) => s.push_str(&format!(
            "[{},{},{},{}]",
            num(r.x0),
            num(r.y0),
            num(r.x1),
            num(r.y1)
        )),
        None => s.push_str("null"),
    }
    s.push_str(",\"pa\":[");
    for (i, (x, y)) in pen_pts.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&format!("[{},{}]", num(*x), num(*y)));
    }
    s.push_str("]}");
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ellipse_bbox_is_not_inflated() {
        let mut doc = Document::new();
        doc.add_shape(
            ShapeKind::Ellipse { rx: 40.0, ry: 20.0 },
            Affine::translate((100.0, 100.0)),
            Style::default(),
        );
        let b = doc.layers[0].shapes[0].bbox();
        assert!((b.width() - 80.0).abs() < 1e-6, "宽 {} 应为 80", b.width());
        assert!((b.height() - 40.0).abs() < 1e-6, "高 {} 应为 40", b.height());
        assert!((b.x0 - 60.0).abs() < 1e-6, "x0 {} 应为 60", b.x0);
    }

    #[test]
    fn color_parse_and_css() {
        assert_eq!(Color::parse("#1e1e22").unwrap().hex(), "#1e1e22");
        assert_eq!(Color::parse("#fff").unwrap().hex(), "#ffffff");
        let c = Color { r: 10, g: 20, b: 30, a: 0.5 };
        assert!(c.css().starts_with("rgba(10,20,30"));
    }

    #[test]
    fn add_and_hit() {
        let mut d = Document::new();
        let style = Style::default();
        let id = d.add_shape(
            ShapeKind::Rect { w: 100.0, h: 50.0, rx: 0.0 },
            Affine::translate((10.0, 10.0)),
            style,
        );
        assert_eq!(d.topmost_at(Point::new(20.0, 20.0), 0.0), Some(id));
        assert_eq!(d.topmost_at(Point::new(500.0, 500.0), 0.0), None);
    }

    #[test]
    fn bbox_respects_transform() {
        let mut d = Document::new();
        let id = d.add_shape(
            ShapeKind::Rect { w: 10.0, h: 10.0, rx: 0.0 },
            Affine::translate((100.0, 100.0)),
            Style::default(),
        );
        let b = d.shape(id).unwrap().bbox();
        assert!((b.x0 - 100.0).abs() < 1e-9);
        assert!((b.x1 - 110.0).abs() < 1e-9);
    }

    #[test]
    fn viewport_roundtrip() {
        let mut v = Viewport::default();
        v.zoom_at(2.0, 200.0, 100.0);
        let s = v.to_screen(Point::new(50.0, 50.0));
        let d = v.to_doc(s.0, s.1);
        assert!((d.x - 50.0).abs() < 1e-6 && (d.y - 50.0).abs() < 1e-6);
    }

    #[test]
    fn ellipse_d_is_valid_shape() {
        let s = Shape {
            id: 1,
            kind: ShapeKind::Ellipse { rx: 20.0, ry: 10.0 },
            transform: Affine::IDENTITY,
            style: Style::default(),
            name: String::new(),
            visible: true,
        };
        let d = s.d();
        assert!(d.starts_with('M') && d.ends_with('Z'));
        assert_eq!(s.anchors().len(), 0);
    }
}