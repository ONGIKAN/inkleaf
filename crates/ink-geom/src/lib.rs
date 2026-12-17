//! ink-geom：采样平滑、变宽笔迹轮廓、路径简化、SVG path 数据输出。
//! 替代 Inkscape 里的 2geom + livarot 在最小编辑闭环内需要的那部分能力。

pub use kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape, Vec2};

/// 一个输入采样点：位置 + 压感。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub x: f64,
    pub y: f64,
    pub p: f64,
}

impl Sample {
    pub fn new(x: f64, y: f64, p: f64) -> Self {
        Self { x, y, p }
    }
    pub fn pt(&self) -> Point {
        Point::new(self.x, self.y)
    }
}

/// 指数移动平均平滑：alpha 越大越跟随原始点，越小越平滑。
pub fn smooth(samples: &[Sample], alpha: f64) -> Vec<Sample> {
    if samples.len() < 3 {
        return samples.to_vec();
    }
    let a = alpha.clamp(0.05, 1.0);
    let mut out = Vec::with_capacity(samples.len());
    let mut sx = samples[0].x;
    let mut sy = samples[0].y;
    out.push(samples[0]);
    for s in &samples[1..] {
        sx += (s.x - sx) * a;
        sy += (s.y - sy) * a;
        out.push(Sample::new(sx, sy, s.p));
    }
    // 末点精确落回，避免笔尖"拖尾"
    if let Some(last) = out.last_mut() {
        let orig = samples[samples.len() - 1];
        last.x = orig.x;
        last.y = orig.y;
    }
    out
}

/// 压感 → 实际线宽。gamma 控制曲线陡缓。
pub fn width_at(base: f64, p: f64, gamma: f64) -> f64 {
    let p = p.clamp(0.0, 1.0);
    base * (0.32 + 0.68 * p.powf(gamma.max(0.05)))
}

/// Douglas–Peucker 简化，保压感。
pub fn simplify(samples: &[Sample], eps: f64) -> Vec<Sample> {
    if samples.len() < 3 {
        return samples.to_vec();
    }
    let mut keep = vec![false; samples.len()];
    keep[0] = true;
    keep[samples.len() - 1] = true;
    let mut stack = vec![(0usize, samples.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        if b <= a + 1 {
            continue;
        }
        let pa = samples[a].pt();
        let pb = samples[b].pt();
        let mut best = 0.0;
        let mut best_i = a;
        for i in (a + 1)..b {
            let d = dist_to_seg(samples[i].pt(), pa, pb);
            if d > best {
                best = d;
                best_i = i;
            }
        }
        if best > eps {
            keep[best_i] = true;
            stack.push((a, best_i));
            stack.push((best_i, b));
        }
    }
    samples
        .iter()
        .zip(keep.iter())
        .filter(|(_, k)| **k)
        .map(|(s, _)| *s)
        .collect()
}

fn dist_to_seg(p: Point, a: Point, b: Point) -> f64 {
    let ab = b - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if len2 < 1e-12 {
        return (p - a).hypot();
    }
    let t = (((p - a).x * ab.x + (p - a).y * ab.y) / len2).clamp(0.0, 1.0);
    (p - (a + ab * t)).hypot()
}

fn dir_of(a: Point, b: Point) -> Vec2 {
    let v = b - a;
    let len = v.hypot();
    if len < 1e-9 {
        Vec2::new(1.0, 0.0)
    } else {
        v / len
    }
}

/// 生成变宽笔迹的填充轮廓（闭合多边形，含圆头端点）。
pub fn stroke_outline(samples: &[Sample], base: f64, gamma: f64) -> BezPath {
    let mut path = BezPath::new();
    let n = samples.len();

    if n == 0 {
        return path;
    }

    // 单点：画一个圆点
    if n == 1 {
        let r = (width_at(base, samples[0].p, gamma) * 0.5).max(0.35);
        let c = samples[0].pt();
        circle_into(&mut path, c, r);
        return path;
    }

    let mut left: Vec<Point> = Vec::with_capacity(n);
    let mut right: Vec<Point> = Vec::with_capacity(n);
    let mut half: Vec<f64> = Vec::with_capacity(n);

    for i in 0..n {
        let d = if i == 0 {
            dir_of(samples[0].pt(), samples[1].pt())
        } else if i == n - 1 {
            dir_of(samples[n - 2].pt(), samples[n - 1].pt())
        } else {
            dir_of(samples[i - 1].pt(), samples[i + 1].pt())
        };
        let nrm = Vec2::new(-d.y, d.x);
        let w = (width_at(base, samples[i].p, gamma) * 0.5).max(0.35);
        half.push(w);
        left.push(samples[i].pt() + nrm * w);
        right.push(samples[i].pt() - nrm * w);
    }

    let d_last = dir_of(samples[n - 2].pt(), samples[n - 1].pt());
    let d_first = dir_of(samples[0].pt(), samples[1].pt());
    let tip_end = samples[n - 1].pt() + d_last * half[n - 1];
    let tip_start = samples[0].pt() - d_first * half[0];

    path.move_to(left[0]);
    for p in left.iter().take(n).skip(1) {
        path.line_to(*p);
    }
    path.quad_to(tip_end, right[n - 1]);
    for i in (0..n - 1).rev() {
        path.line_to(right[i]);
    }
    path.quad_to(tip_start, left[0]);
    path.close_path();
    path
}

fn circle_into(path: &mut BezPath, c: Point, r: f64) {
    let k = 0.552_284_749_8 * r;
    path.move_to(Point::new(c.x + r, c.y));
    path.curve_to(
        Point::new(c.x + r, c.y + k),
        Point::new(c.x + k, c.y + r),
        Point::new(c.x, c.y + r),
    );
    path.curve_to(
        Point::new(c.x - k, c.y + r),
        Point::new(c.x - r, c.y + k),
        Point::new(c.x - r, c.y),
    );
    path.curve_to(
        Point::new(c.x - r, c.y - k),
        Point::new(c.x - k, c.y - r),
        Point::new(c.x, c.y - r),
    );
    path.curve_to(
        Point::new(c.x + k, c.y - r),
        Point::new(c.x + r, c.y - k),
        Point::new(c.x + r, c.y),
    );
    path.close_path();
}

/// 数值 → SVG 路径里的紧凑字符串。
pub fn num(v: f64) -> String {
    if v.abs() < 0.0005 {
        return "0".to_string();
    }
    let s = format!("{:.3}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    if s == "-0" {
        "0".to_string()
    } else {
        s
    }
}

/// BezPath → SVG path data。
pub fn path_to_d(path: &BezPath) -> String {
    let mut out = String::new();
    for el in path.elements() {
        match el {
            PathEl::MoveTo(p) => {
                out.push('M');
                out.push_str(&num(p.x));
                out.push(' ');
                out.push_str(&num(p.y));
            }
            PathEl::LineTo(p) => {
                out.push('L');
                out.push_str(&num(p.x));
                out.push(' ');
                out.push_str(&num(p.y));
            }
            PathEl::QuadTo(c, p) => {
                out.push('Q');
                out.push_str(&num(c.x));
                out.push(' ');
                out.push_str(&num(c.y));
                out.push(' ');
                out.push_str(&num(p.x));
                out.push(' ');
                out.push_str(&num(p.y));
            }
            PathEl::CurveTo(c1, c2, p) => {
                out.push('C');
                out.push_str(&num(c1.x));
                out.push(' ');
                out.push_str(&num(c1.y));
                out.push(' ');
                out.push_str(&num(c2.x));
                out.push(' ');
                out.push_str(&num(c2.y));
                out.push(' ');
                out.push_str(&num(p.x));
                out.push(' ');
                out.push_str(&num(p.y));
            }
            PathEl::ClosePath => out.push('Z'),
        }
    }
    out
}

/// 把坐标点批量平移（节点编辑用）。
pub fn translate_path(path: &BezPath, from: Point, to: Point) -> BezPath {
    let d = to - from;
    let mut out = BezPath::new();
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => out.move_to(p + d),
            PathEl::LineTo(p) => out.line_to(p + d),
            PathEl::QuadTo(c, p) => out.quad_to(c + d, p + d),
            PathEl::CurveTo(c1, c2, p) => out.curve_to(c1 + d, c2 + d, p + d),
            PathEl::ClosePath => out.close_path(),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_keeps_endpoints_and_length() {
        let s = vec![
            Sample::new(0.0, 0.0, 0.5),
            Sample::new(10.0, 5.0, 0.6),
            Sample::new(20.0, 0.0, 0.7),
        ];
        let o = smooth(&s, 0.5);
        assert_eq!(o.len(), s.len());
        assert!((o[2].x - 20.0).abs() < 1e-9);
        assert!(o[1].y < 5.0);
    }

    #[test]
    fn width_curve_monotonic() {
        let a = width_at(4.0, 0.1, 2.0);
        let b = width_at(4.0, 0.9, 2.0);
        assert!(a < b);
        assert!(a >= 1.0 && b <= 4.0);
    }

    #[test]
    fn outline_is_closed_and_bounded() {
        let s: Vec<Sample> = (0..20)
            .map(|i| Sample::new(i as f64, (i as f64 * 0.3).sin() * 10.0, 0.5))
            .collect();
        let p = stroke_outline(&s, 4.0, 2.0);
        let bb = p.bounding_box();
        assert!(bb.width() > 15.0);
        assert!(bb.height() > 2.0);
        let d = path_to_d(&p);
        assert!(d.starts_with('M'));
        assert!(d.ends_with('Z'));
    }

    #[test]
    fn simplify_removes_collinear() {
        let s: Vec<Sample> = (0..=10).map(|i| Sample::new(i as f64, 0.0, 0.5)).collect();
        let out = simplify(&s, 0.5);
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn path_d_roundtrip_length() {
        let mut p = BezPath::new();
        p.move_to((0.0, 0.0));
        p.line_to((10.0, 0.0));
        p.line_to((10.0, 10.0));
        p.close_path();
        assert_eq!(path_to_d(&p), "M0 0L10 0L10 10Z");
    }
}