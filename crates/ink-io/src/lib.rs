//! ink-io：SVG 读写。写是保真的（保留每个对象自己的 transform / 样式），
//! 读是尽力而为的（path / rect / circle / ellipse / line / g）。

use ink_core::{Color, Document, LineCap, LineJoin, Paint, ShapeKind, Style};
use ink_geom::{num, Affine, BezPath, Point, Rect, Shape as _};
use roxmltree::Node;
use std::collections::HashMap;

pub fn to_svg(doc: &Document, w: f64, h: f64) -> String {
    let mut body = String::new();
    let mut defs = String::new();
    let mut gid: u32 = 0;

    for layer in &doc.layers {
        if !layer.visible {
            continue;
        }
        body.push_str("  <g>\n");
        for sh in &layer.shapes {
            if !sh.visible {
                continue;
            }
            let co = sh.transform.as_coeffs();
            let mut attrs = String::new();
            if co != [1.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
                attrs.push_str(&format!(
                    " transform=\"matrix({} {} {} {} {} {})\"",
                    num(co[0]),
                    num(co[1]),
                    num(co[2]),
                    num(co[3]),
                    num(co[4]),
                    num(co[5])
                ));
            }
            match &sh.style.fill {
                Some(p) => attrs.push_str(&paint_attrs(p, "fill", &mut defs, &mut gid)),
                None => attrs.push_str(" fill=\"none\""),
            }
            if let Some(p) = &sh.style.stroke {
                attrs.push_str(&paint_attrs(p, "stroke", &mut defs, &mut gid));
                attrs.push_str(&format!(" stroke-width=\"{}\"", num(sh.style.stroke_width)));
                attrs.push_str(&format!(" stroke-linecap=\"{}\"", sh.style.cap.svg()));
                attrs.push_str(&format!(" stroke-linejoin=\"{}\"", sh.style.join.svg()));
                if !sh.style.dash.is_empty() {
                    let d: Vec<String> = sh.style.dash.iter().map(|v| num(*v)).collect();
                    attrs.push_str(&format!(" stroke-dasharray=\"{}\"", d.join(",")));
                }
            }
            if sh.style.opacity < 0.999 {
                attrs.push_str(&format!(" opacity=\"{}\"", num(sh.style.opacity)));
            }
            match &sh.kind {
                ShapeKind::Path(p) => {
                    body.push_str(&format!(
                        "    <path d=\"{}\"{}/>\n",
                        ink_geom::path_to_d(p),
                        attrs
                    ));
                }
                ShapeKind::Rect { w, h, rx } => {
                    if *rx > 0.001 {
                        body.push_str(&format!(
                            "    <rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\" rx=\"{}\"{}/>\n",
                            num(*w),
                            num(*h),
                            num(*rx),
                            attrs
                        ));
                    } else {
                        body.push_str(&format!(
                            "    <rect x=\"0\" y=\"0\" width=\"{}\" height=\"{}\"{}/>\n",
                            num(*w),
                            num(*h),
                            attrs
                        ));
                    }
                }
                ShapeKind::Ellipse { rx, ry } => {
                    body.push_str(&format!(
                        "    <ellipse cx=\"0\" cy=\"0\" rx=\"{}\" ry=\"{}\"{}/>\n",
                        num(*rx),
                        num(*ry),
                        attrs
                    ));
                }
            }
        }
        body.push_str("  </g>\n");
    }

    let mut s = String::with_capacity(4096);
    s.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    s.push_str(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">\n",
        num(w),
        num(h),
        num(w),
        num(h)
    ));
    if !defs.is_empty() {
        s.push_str("  <defs>\n");
        s.push_str(&defs);
        s.push_str("  </defs>\n");
    }
    s.push_str(&body);
    s.push_str("</svg>\n");
    s
}

/// 把 Paint 写成属性；渐变额外往 defs 里写一个 gradient 节点。
fn paint_attrs(p: &Paint, kind: &str, defs: &mut String, gid: &mut u32) -> String {
    match p {
        Paint::Solid(c) => {
            let mut a = format!(" {}=\"{}\"", kind, c.hex());
            if c.a < 0.999 {
                a.push_str(&format!(" {}-opacity=\"{}\"", kind, num(c.a)));
            }
            a
        }
        Paint::LinearB {
            x1,
            y1,
            x2,
            y2,
            stops,
        } => {
            *gid += 1;
            let id = format!("pk{}", gid);
            defs.push_str(&format!(
                "    <linearGradient id=\"{}\" x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\">\n",
                id,
                num(*x1),
                num(*y1),
                num(*x2),
                num(*y2)
            ));
            defs.push_str(&stops_xml(stops, 6));
            defs.push_str("    </linearGradient>\n");
            format!(" {}=\"url(#{})\"", kind, id)
        }
        Paint::RadialB { cx, cy, r, stops } => {
            *gid += 1;
            let id = format!("pk{}", gid);
            defs.push_str(&format!(
                "    <radialGradient id=\"{}\" cx=\"{}\" cy=\"{}\" r=\"{}\">\n",
                id,
                num(*cx),
                num(*cy),
                num(*r)
            ));
            defs.push_str(&stops_xml(stops, 6));
            defs.push_str("    </radialGradient>\n");
            format!(" {}=\"url(#{})\"", kind, id)
        }
    }
}

fn stops_xml(stops: &[(f64, Color)], indent: usize) -> String {
    let pad = " ".repeat(indent);
    let mut s = String::new();
    for (o, c) in stops {
        s.push_str(&format!(
            "{}<stop offset=\"{}\" stop-color=\"{}\"",
            pad,
            num(*o),
            c.hex()
        ));
        if c.a < 0.999 {
            s.push_str(&format!(" stop-opacity=\"{}\"", num(c.a)));
        }
        s.push_str("/>\n");
    }
    s
}

pub fn from_svg(src: &str) -> Result<Document, String> {
    let tree = roxmltree::Document::parse(src).map_err(|e| e.to_string())?;
    let root = tree.root_element();
    let mut doc = Document::new();
    let mut grads: HashMap<String, GradRaw> = HashMap::new();
    for n in root.descendants().filter(|n| n.is_element()) {
        let tag = n.tag_name().name();
        if tag == "linearGradient" || tag == "radialGradient" {
            if let Some(id) = n.attribute("id") {
                grads.insert(id.to_string(), GradRaw::read(n, tag == "radialGradient"));
            }
        }
    }
    walk(root, Affine::IDENTITY, &mut doc, &grads);
    Ok(doc)
}

/// 渐变定义（读入时的中间形态）
#[derive(Clone, Debug)]
struct GradRaw {
    radial: bool,
    coords: [f64; 4],
    stops: Vec<(f64, Color)>,
    bbox_units: bool,
}

impl GradRaw {
    fn read(n: Node, radial: bool) -> GradRaw {
        let units = n.attribute("gradientUnits").unwrap_or("objectBoundingBox");
        let bbox_units = units != "userSpaceOnUse";
        let coords = if radial {
            [
                attr_num(n, "cx").unwrap_or(0.5),
                attr_num(n, "cy").unwrap_or(0.5),
                attr_num(n, "r").unwrap_or(0.5),
                0.0,
            ]
        } else {
            [
                attr_num(n, "x1").unwrap_or(0.0),
                attr_num(n, "y1").unwrap_or(0.0),
                attr_num(n, "x2").unwrap_or(1.0),
                attr_num(n, "y2").unwrap_or(0.0),
            ]
        };
        let mut stops = Vec::new();
        for st in n.children().filter(|c| c.is_element() && c.tag_name().name() == "stop") {
            let off = st
                .attribute("offset")
                .map(|v| v.trim().trim_end_matches('%').parse::<f64>().unwrap_or(0.0))
                .unwrap_or(0.0);
            let off = if off > 1.0 { off / 100.0 } else { off };
            let col = st
                .attribute("stop-color")
                .and_then(Color::parse)
                .unwrap_or(Color::rgb(0, 0, 0));
            let mut col = col;
            if let Some(op) = st.attribute("stop-opacity").and_then(|v| v.parse::<f64>().ok()) {
                col.a = op;
            }
            stops.push((off.clamp(0.0, 1.0), col));
        }
        if stops.is_empty() {
            stops = vec![(0.0, Color::rgb(0, 0, 0)), (1.0, Color::rgb(255, 255, 255))];
        }
        GradRaw {
            radial,
            coords,
            stops,
            bbox_units,
        }
    }

    /// 统一转成包围盒归一化坐标
    fn resolve(&self, bbox: Rect) -> Paint {
        let (bw, bh) = (bbox.width().max(1e-6), bbox.height().max(1e-6));
        let nx = |x: f64| {
            if self.bbox_units {
                x
            } else {
                (x - bbox.x0) / bw
            }
        };
        let ny = |y: f64| {
            if self.bbox_units {
                y
            } else {
                (y - bbox.y0) / bh
            }
        };
        if self.radial {
            let r = if self.bbox_units {
                self.coords[2]
            } else {
                self.coords[2] / bw.max(bh)
            };
            Paint::RadialB {
                cx: nx(self.coords[0]),
                cy: ny(self.coords[1]),
                r,
                stops: self.stops.clone(),
            }
        } else {
            Paint::LinearB {
                x1: nx(self.coords[0]),
                y1: ny(self.coords[1]),
                x2: nx(self.coords[2]),
                y2: ny(self.coords[3]),
                stops: self.stops.clone(),
            }
        }
    }
}

fn walk(node: Node, ctm: Affine, doc: &mut Document, grads: &HashMap<String, GradRaw>) {
    for ch in node.children().filter(|n| n.is_element()) {
        let name = ch.tag_name().name();
        let tr = ctm
            * ch
                .attribute("transform")
                .map(parse_transform)
                .unwrap_or(Affine::IDENTITY);
        match name {
            "g" | "svg" | "a" | "switch" => walk(ch, tr, doc, grads),
            "defs" | "linearGradient" | "radialGradient" => {}
            "path" => {
                if let Some(d) = ch.attribute("d") {
                    let p = parse_path(d);
                    if p.elements().len() > 1 {
                        let bb = p.bounding_box();
                        if bb.width() > 0.01 || bb.height() > 0.01 {
                            let st = read_style(ch, grads, bb);
                            doc.add_shape(ShapeKind::Path(p), tr, st);
                        }
                    }
                }
            }
            "rect" => {
                let w = attr_num(ch, "width").unwrap_or(0.0);
                let h = attr_num(ch, "height").unwrap_or(0.0);
                if w > 0.0 && h > 0.0 {
                    let rx = attr_num(ch, "rx").unwrap_or(0.0);
                    let x = attr_num(ch, "x").unwrap_or(0.0);
                    let y = attr_num(ch, "y").unwrap_or(0.0);
                    doc.add_shape(
                        ShapeKind::Rect { w, h, rx },
                        tr * Affine::translate((x, y)),
                        read_style(ch, grads, Rect::new(0.0, 0.0, w, h)),
                    );
                }
            }
            "circle" | "ellipse" => {
                let rx = if name == "circle" {
                    attr_num(ch, "r").unwrap_or(0.0)
                } else {
                    attr_num(ch, "rx").unwrap_or(0.0)
                };
                let ry = if name == "circle" {
                    attr_num(ch, "r").unwrap_or(0.0)
                } else {
                    attr_num(ch, "ry").unwrap_or(rx)
                };
                if rx > 0.0 && ry > 0.0 {
                    let cx = attr_num(ch, "cx").unwrap_or(0.0);
                    let cy = attr_num(ch, "cy").unwrap_or(0.0);
                    doc.add_shape(
                        ShapeKind::Ellipse { rx, ry },
                        tr * Affine::translate((cx, cy)),
                        read_style(ch, grads, Rect::new(-rx, -ry, rx, ry)),
                    );
                }
            }
            "line" => {
                let x1 = attr_num(ch, "x1").unwrap_or(0.0);
                let y1 = attr_num(ch, "y1").unwrap_or(0.0);
                let x2 = attr_num(ch, "x2").unwrap_or(0.0);
                let y2 = attr_num(ch, "y2").unwrap_or(0.0);
                let mut p = BezPath::new();
                p.move_to((x1, y1));
                p.line_to((x2, y2));
                let bb = Rect::new(x1.min(x2), y1.min(y2), x1.max(x2), y1.max(y2));
                let mut st = read_style(ch, grads, bb);
                st.fill = None;
                if st.stroke.is_none() {
                    st.stroke = Some(Paint::solid(Color::rgb(30, 30, 34)));
                }
                doc.add_shape(ShapeKind::Path(p), tr, st);
            }
            _ => {}
        }
    }
}

fn attr_num(n: Node, key: &str) -> Option<f64> {
    n.attribute(key).and_then(|v| {
        v.trim()
            .trim_end_matches("px")
            .trim_end_matches('%')
            .parse::<f64>()
            .ok()
    })
}

fn read_paint(v: &str, grads: &HashMap<String, GradRaw>, bbox: Rect) -> Option<Paint> {
    let v = v.trim();
    if v == "none" || v.is_empty() {
        return None;
    }
    if let Some(rest) = v.strip_prefix("url(") {
        let id = rest.trim_end_matches(')').trim().trim_start_matches('#');
        return grads.get(id).map(|g| g.resolve(bbox));
    }
    Color::parse(v).map(Paint::solid)
}

fn read_style(n: Node, grads: &HashMap<String, GradRaw>, bbox: Rect) -> Style {
    let mut st = Style::default();
    match n.attribute("fill") {
        Some("none") => st.fill = None,
        Some(v) => {
            if let Some(p) = read_paint(v, grads, bbox) {
                st.fill = Some(p);
            }
        }
        None => {}
    }
    if let Some(op) = attr_num(n, "fill-opacity") {
        if let Some(f) = st.fill.as_mut() {
            match f {
                Paint::Solid(c) => c.a = op,
                Paint::LinearB { stops, .. } | Paint::RadialB { stops, .. } => {
                    for s in stops.iter_mut() {
                        s.1.a *= op;
                    }
                }
            }
        }
    }
    if let Some(v) = n.attribute("stroke") {
        if v != "none" {
            st.stroke = read_paint(v, grads, bbox);
        }
    }
    if let Some(w) = attr_num(n, "stroke-width") {
        st.stroke_width = w;
    }
    if let Some(o) = attr_num(n, "opacity") {
        st.opacity = o;
    }
    if let Some(v) = n.attribute("stroke-linecap") {
        st.cap = LineCap::from_svg(v);
    } else if st.stroke.is_some() {
        // SVG 默认 butt，而我们的默认是 round：只在显式无描边时不动
        st.cap = LineCap::Butt;
    }
    if let Some(v) = n.attribute("stroke-linejoin") {
        st.join = LineJoin::from_svg(v);
    } else if st.stroke.is_some() {
        st.join = LineJoin::Miter;
    }
    if let Some(v) = n.attribute("stroke-dasharray") {
        if v.trim() != "none" {
            st.dash = v
                .split(|c| c == ',' || c == ' ')
                .filter(|t| !t.is_empty())
                .filter_map(|t| t.parse::<f64>().ok())
                .collect();
        }
    }
    st
}

pub fn parse_transform(s: &str) -> Affine {
    let mut out = Affine::IDENTITY;
    let mut rest = s;
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim().trim_end_matches(',').trim();
        let close = match rest[open..].find(')') {
            Some(c) => open + c,
            None => break,
        };
        let args: Vec<f64> = rest[open + 1..close]
            .split(|c: char| c == ',' || c.is_whitespace())
            .filter(|t| !t.is_empty())
            .filter_map(|t| t.parse::<f64>().ok())
            .collect();
        let m = match name {
            "matrix" if args.len() >= 6 => Affine::new([args[0], args[1], args[2], args[3], args[4], args[5]]),
            "translate" if !args.is_empty() => {
                Affine::translate((args[0], *args.get(1).unwrap_or(&0.0)))
            }
            "scale" if !args.is_empty() => Affine::scale_non_uniform(args[0], *args.get(1).unwrap_or(&args[0])),
            "rotate" if args.len() == 1 => Affine::rotate(args[0].to_radians()),
            "rotate" if args.len() >= 3 => {
                Affine::translate((args[1], args[2]))
                    * Affine::rotate(args[0].to_radians())
                    * Affine::translate((-args[1], -args[2]))
            }
            "skewX" if !args.is_empty() => Affine::skew(args[0].to_radians(), 0.0),
            "skewY" if !args.is_empty() => Affine::skew(0.0, args[0].to_radians()),
            _ => Affine::IDENTITY,
        };
        out *= m;
        rest = &rest[close + 1..];
    }
    out
}

#[derive(Clone, Copy, Debug)]
enum Tok {
    Cmd(char),
    Num(f64),
}

fn tokenize(d: &str) -> Vec<Tok> {
    let b: Vec<char> = d.chars().collect();
    let mut i = 0;
    let mut out = Vec::new();
    while i < b.len() {
        let c = b[i];
        if c.is_whitespace() || c == ',' {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() {
            out.push(Tok::Cmd(c));
            i += 1;
            continue;
        }
        let start = i;
        if c == '-' || c == '+' {
            i += 1;
        }
        while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
            i += 1;
        }
        if i < b.len() && (b[i] == 'e' || b[i] == 'E') && i + 1 < b.len() && (b[i + 1].is_ascii_digit() || b[i + 1] == '-' || b[i + 1] == '+') {
            i += 1;
            if b[i] == '-' || b[i] == '+' {
                i += 1;
            }
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
        }
        let s: String = b[start..i].iter().collect();
        if let Ok(v) = s.parse::<f64>() {
            out.push(Tok::Num(v));
        }
        if i == start {
            i += 1;
        }
    }
    out
}

pub fn parse_path(d: &str) -> BezPath {
    let toks = tokenize(d);
    let mut p = BezPath::new();
    let mut i = 0usize;
    let mut cur = Point::ZERO;
    let mut sub = Point::ZERO;
    let mut cmd = 'M';
    let mut last_cubic: Option<Point> = None;
    let mut last_quad: Option<Point> = None;

    while i < toks.len() {
        if let Tok::Cmd(c) = toks[i] {
            cmd = c;
            i += 1;
            if cmd == 'Z' || cmd == 'z' {
                p.close_path();
                cur = sub;
                last_cubic = None;
                last_quad = None;
                continue;
            }
        }
        let rel = cmd.is_ascii_lowercase();
        let up = cmd.to_ascii_uppercase();
        let need = match up {
            'M' | 'L' | 'T' => 2,
            'H' | 'V' => 1,
            'C' => 6,
            'S' | 'Q' => 4,
            'A' => 7,
            _ => 0,
        };
        if need == 0 {
            i += 1;
            continue;
        }
        if i + need > toks.len() {
            break;
        }
        let mut v = [0.0f64; 7];
        let mut ok = true;
        for k in 0..need {
            match toks[i + k] {
                Tok::Num(n) => v[k] = n,
                Tok::Cmd(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if !ok {
            continue;
        }
        let off = if rel { cur } else { Point::ZERO };
        let pt = |x: f64, y: f64| Point::new(x + off.x, y + off.y);
        match up {
            'M' => {
                let q = pt(v[0], v[1]);
                if i == 0 || p.elements().is_empty() {
                    p.move_to(q);
                } else {
                    p.move_to(q);
                }
                sub = q;
                cur = q;
                last_cubic = None;
                last_quad = None;
                cmd = if rel { 'l' } else { 'L' };
            }
            'L' => {
                let q = pt(v[0], v[1]);
                p.line_to(q);
                cur = q;
                last_cubic = None;
                last_quad = None;
            }
            'H' => {
                let q = Point::new(if rel { cur.x + v[0] } else { v[0] }, cur.y);
                p.line_to(q);
                cur = q;
                last_cubic = None;
                last_quad = None;
            }
            'V' => {
                let q = Point::new(cur.x, if rel { cur.y + v[0] } else { v[0] });
                p.line_to(q);
                cur = q;
                last_cubic = None;
                last_quad = None;
            }
            'C' => {
                let c1 = pt(v[0], v[1]);
                let c2 = pt(v[2], v[3]);
                let q = pt(v[4], v[5]);
                p.curve_to(c1, c2, q);
                cur = q;
                last_cubic = Some(c2);
                last_quad = None;
            }
            'S' => {
                let c1 = match last_cubic {
                    Some(c) => (cur.to_vec2() * 2.0 - c.to_vec2()).to_point(),
                    None => cur,
                };
                let c2 = pt(v[0], v[1]);
                let q = pt(v[2], v[3]);
                p.curve_to(c1, c2, q);
                cur = q;
                last_cubic = Some(c2);
                last_quad = None;
            }
            'Q' => {
                let c = pt(v[0], v[1]);
                let q = pt(v[2], v[3]);
                p.quad_to(c, q);
                cur = q;
                last_quad = Some(c);
                last_cubic = None;
            }
            'T' => {
                let c = match last_quad {
                    Some(prev) => (cur.to_vec2() * 2.0 - prev.to_vec2()).to_point(),
                    None => cur,
                };
                let q = pt(v[0], v[1]);
                p.quad_to(c, q);
                cur = q;
                last_quad = Some(c);
                last_cubic = None;
            }
            'A' => {
                // 圆弧降级为直线端点：本项目自身输出不使用 A
                let q = pt(v[5], v[6]);
                p.line_to(q);
                cur = q;
                last_cubic = None;
                last_quad = None;
            }
            _ => {}
        }
        i += need;
    }
    p
}

/// 从 SVG 里读画布尺寸，拿不到就用内容包围盒。
pub fn svg_size(doc: &Document) -> (f64, f64) {
    let mut bb: Option<Rect> = None;
    for l in &doc.layers {
        for s in &l.shapes {
            let b = s.bbox();
            bb = Some(match bb {
                None => b,
                Some(x) => x.union(b),
            });
        }
    }
    match bb {
        Some(b) if b.width() > 1.0 && b.height() > 1.0 => (b.width() + b.x0 * 2.0, b.height() + b.y0 * 2.0),
        _ => (1200.0, 1600.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ink_core::Style;
    use ink_geom::Point;

    #[test]
    fn dash_and_cap_roundtrip() {
        let mut doc = Document::new();
        let id = doc.add_shape(
            ShapeKind::Rect { w: 30.0, h: 20.0, rx: 0.0 },
            Affine::IDENTITY,
            Style::default(),
        );
        if let Some(s) = doc.shape_mut(id) {
            s.style.stroke = Some(Paint::solid(Color::rgb(0, 0, 255)));
            s.style.stroke_width = 2.0;
            s.style.dash = vec![8.0, 4.0];
            s.style.cap = LineCap::Round;
            s.style.join = LineJoin::Bevel;
        }
        let svg = to_svg(&doc, 200.0, 200.0);
        assert!(svg.contains("stroke-dasharray=\"8,4\""), "{svg}");
        assert!(svg.contains("stroke-linecap=\"round\""));
        assert!(svg.contains("stroke-linejoin=\"bevel\""));
        let back = from_svg(&svg).expect("应能解析");
        assert!(back.shape_count() >= 1, "应读回至少一个对象");
        let sh = &back.layers[0].shapes[0];
        assert_eq!(sh.style.dash, vec![8.0, 4.0], "虚线应回读");
        assert_eq!(sh.style.join, LineJoin::Bevel);
        assert_eq!(sh.style.cap, LineCap::Round);
    }

    #[test]
    fn path_parse_basic() {
        let p = parse_path("M0 0L10 0L10 10Z");
        assert_eq!(p.elements().len(), 4);
        let bb = p.bounding_box();
        assert!((bb.width() - 10.0).abs() < 1e-6);
    }

    #[test]
    fn path_parse_relative_and_curves() {
        let p = parse_path("M10 10 l5 0 c1 2 3 4 5 6 q2 2 4 0 z");
        assert!(p.elements().len() >= 5);
        let bb = p.bounding_box();
        assert!(bb.x0 >= 10.0 - 1e-6);
    }

    #[test]
    fn transform_matrix_and_translate() {
        let a = parse_transform("translate(10,20) matrix(1 0 0 1 5 5)");
        let p = a * Point::new(0.0, 0.0);
        assert!((p.x - 15.0).abs() < 1e-9);
        assert!((p.y - 25.0).abs() < 1e-9);
    }

    #[test]
    fn save_then_load_roundtrip() {
        let mut doc = Document::new();
        doc.add_shape(
            ShapeKind::Rect { w: 100.0, h: 40.0, rx: 0.0 },
            Affine::translate((10.0, 20.0)),
            Style::default(),
        );
        doc.add_shape(
            ShapeKind::Ellipse { rx: 30.0, ry: 15.0 },
            Affine::translate((200.0, 100.0)),
            Style::default(),
        );
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((50.0, 50.0));
        p.line_to((80.0, 10.0));
        p.close_path();
        doc.add_shape(ShapeKind::Path(p), Affine::IDENTITY, Style::default());

        let svg = to_svg(&doc, 800.0, 600.0);
        assert!(svg.contains("<svg"));
        assert!(svg.contains("<rect"));
        assert!(svg.contains("<ellipse"));
        assert!(svg.contains("<path"));

        let doc2 = from_svg(&svg).unwrap();
        assert_eq!(doc2.shape_count(), 3);
        let b = doc2.layers[0].shapes[0].bbox();
        assert!((b.x0 - 10.0).abs() < 0.01);
    }

    #[test]
    fn load_handles_style_and_none_fill() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg"><rect x="5" y="5" width="20" height="20" fill="none" stroke="#ff0000" stroke-width="2"/></svg>"##;
        let doc = from_svg(svg).unwrap();
        let s = &doc.layers[0].shapes[0];
        assert!(s.style.fill.is_none());
        assert_eq!(s.style.stroke.as_ref().unwrap().as_solid().unwrap().hex(), "#ff0000");
        assert!((s.style.stroke_width - 2.0).abs() < 1e-9);
    }

    #[test]
    fn gradient_roundtrip() {
        let mut doc = Document::new();
        let mut st = Style::default();
        st.fill = Some(ink_core::linear_fade(Color::rgb(0, 145, 255), false));
        doc.add_shape(ShapeKind::Rect { w: 100.0, h: 50.0, rx: 0.0 }, Affine::IDENTITY, st);
        let svg = to_svg(&doc, 200.0, 200.0);
        assert!(svg.contains("<linearGradient"), "没写出渐变定义: {}", svg);
        assert!(svg.contains("fill=\"url(#pk1)\""), "没引用渐变: {}", svg);
        let back = from_svg(&svg).unwrap();
        let sh = &back.layers[0].shapes[0];
        match &sh.style.fill {
            Some(Paint::LinearB { x2, stops, .. }) => {
                assert!((x2 - 1.0).abs() < 1e-6, "x2={}", x2);
                assert_eq!(stops.len(), 2);
                assert!((stops[1].1.a - 0.0).abs() < 1e-6, "末端应透明");
            }
            other => panic!("回读不是线性渐变: {:?}", other),
        }
    }

    #[test]
    fn radial_gradient_written() {
        let mut doc = Document::new();
        let mut st = Style::default();
        st.fill = Some(ink_core::radial_fade(Color::rgb(229, 72, 77), false));
        doc.add_shape(ShapeKind::Ellipse { rx: 40.0, ry: 40.0 }, Affine::IDENTITY, st);
        let svg = to_svg(&doc, 100.0, 100.0);
        assert!(svg.contains("<radialGradient"));
        assert!(svg.contains("<stop offset=\"1\""));
    }

    #[test]
    fn userspace_gradient_is_normalized() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
        <defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="50" y2="0">
        <stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#ffffff"/></linearGradient></defs>
        <rect x="0" y="0" width="50" height="20" fill="url(#g)"/></svg>"##;
        let doc = from_svg(svg).unwrap();
        match &doc.layers[0].shapes[0].style.fill {
            Some(Paint::LinearB { x2, .. }) => assert!((x2 - 1.0).abs() < 1e-6, "x2={} 应为 1.0", x2),
            other => panic!("不是线性渐变: {:?}", other),
        }
    }
}
