//! Interval enclosures of a NURBS curve's derivatives over an interval of its parameter
//! ([`curve_derivs_over`] and its shifted forms), with the B-spline basis they are built on:
//! [`knot`], [`span`] and [`ders_basis_flat`] over a [`Mat`].
//!
//! Moved, unchanged, from `blend::fillet_section::certificate` (the curve's enclosures and
//! [`NurbsCurve`]) and `blend::fillet_section::station` (the basis), which re-export them: the
//! B-spline curve's own check reads the enclosures ([`crate::nurbs::b_spline_curve`]'s kink
//! bounds), and the nurbs layer does not reach into the blend. The errors keep the operation
//! name they had there, so no message changes.
//!
//! Fork: `sm_NurbsCurve`, `sm_NurbsCurveOf`, `sm_CurveDerivsOver`, `sm_Span` and `sm_DersBasis`
//! in `source/SMLib/src/SmFilletSection.cpp` (tangency-labs/smlib).

use crate::blend::fillet_section::interval::{cmax, cmin, Ivl};
use crate::blend::fillet_section::series::{v_hull, GnScalar, V3, VZ};
use crate::error::blend::{BlendFailure, SectionDegeneracy, SectionLimit};
use crate::error::{Result, SolidError};
use crate::geom::nurbs_enclosure::{at1, pw_at, IZ};
use crate::nurbs::b_spline_curve::BSplineCurve;

/// The operation the errors name: the module these came from (no message changes).
const OP: &str = "blend::fillet_section::certificate";

/// A row-major matrix read and written by signed indices, as the fork's nested vectors
/// are; an index outside it reads 0 and is not written (the fork's indices stay inside).
#[derive(Clone, Debug)]
pub struct Mat<T> {
    cols: usize,
    pub(crate) data: Vec<T>,
}

impl<T: GnScalar> Mat<T> {
    /// A `rows` by `cols` matrix of zeros.
    pub fn zeros(rows: usize, cols: usize) -> Self {
        Self {
            cols,
            data: vec![T::of(0.0); rows * cols],
        }
    }

    fn index(&self, i: isize, j: isize) -> Option<usize> {
        let i = usize::try_from(i).ok()?;
        let j = usize::try_from(j).ok()?;
        if j >= self.cols {
            return None;
        }
        Some(i * self.cols + j)
    }

    /// The entry at `(i, j)`, 0 outside the matrix.
    pub fn at(&self, i: isize, j: isize) -> T {
        self.index(i, j)
            .and_then(|x| self.data.get(x))
            .copied()
            .unwrap_or_else(|| T::of(0.0))
    }

    /// Sets the entry at `(i, j)`; an index outside the matrix is not written.
    pub fn set(&mut self, i: isize, j: isize, v: T) {
        if let Some(x) = self.index(i, j).and_then(|x| self.data.get_mut(x)) {
            *x = v;
        }
    }
}

/// `crU[i]` of a knot vector by a signed index (NaN outside it: never, for the fork's
/// indices, and a NaN shows in the result if it did).
#[inline]
pub fn knot(u: &[f64], i: isize) -> f64 {
    usize::try_from(i)
        .ok()
        .and_then(|i| u.get(i))
        .copied()
        .unwrap_or(f64::NAN)
}

/// `sm_Span`: the span k (`U[k] <= u < U[k+1]`, `p <= k < n`) of a parameter, the end spans
/// continued past the knots' range.
#[must_use]
pub fn span(u: &[f64], p: usize, n: usize, x: f64) -> usize {
    let mut k = p;
    while k + 1 < n && x >= knot(u, k as isize + 1) {
        k += 1;
    }
    while k > p && knot(u, k as isize) >= knot(u, k as isize + 1) {
        k -= 1;
    }
    k
}

/// Maximum B-spline degree handled with stack buffers in [`ders_basis_into`].
pub(crate) const MAX_STACK_DEG: usize = 8;
const MAX_STACK_DIM: usize = MAX_STACK_DEG + 1;

/// Shared B-spline basis-derivative recurrence operating on caller-provided scratch slices
/// (`ndu` of length `(p + 1)^2`, `left`/`right` of length `p + 1`, `a` of length `2 * (p + 1)`).
#[inline]
#[allow(clippy::too_many_arguments)]
fn ders_basis_with_scratch<T: GnScalar>(
    u: &[f64],
    k: usize,
    p: usize,
    x: T,
    d: usize,
    ndu: &mut [T],
    left: &mut [T],
    right: &mut [T],
    a: &mut [T],
    out: &mut [T],
) {
    let stride = p + 1;
    let zero = T::of(0.0);
    let ki = k as isize;
    let at = |s: &[T], idx: usize| s.get(idx).copied().unwrap_or(zero);
    let set = |s: &mut [T], idx: usize, v: T| {
        if let Some(slot) = s.get_mut(idx) {
            *slot = v;
        }
    };
    set(ndu, 0, T::of(1.0));
    for j in 1..=p {
        let ji = j as isize;
        set(left, j, x - T::of(knot(u, ki + 1 - ji)));
        set(right, j, T::of(knot(u, ki + ji)) - x);
        let mut saved = zero;
        for r in 0..j {
            let ri = r as isize;
            // the knots are exact: their difference is rounded in T (outward for an
            // interval), never as a double first (#2559)
            let denom = T::of(knot(u, ki + ri + 1)) - T::of(knot(u, ki + 1 - ji + ri));
            set(ndu, j * stride + r, denom);
            let temp = at(ndu, r * stride + (j - 1)) / denom;
            set(ndu, r * stride + j, saved + at(right, r + 1) * temp);
            saved = at(left, j - r) * temp;
        }
        set(ndu, j * stride + j, saved);
    }
    for j in 0..=p {
        set(out, j, at(ndu, j * stride + p));
    }
    let du = d.min(p);
    for r in 0..=p {
        let (mut s1, mut s2) = (0usize, 1usize);
        set(a, 0, T::of(1.0));
        for kk in 1..=du {
            let mut dd = zero;
            let rk = r as isize - kk as isize;
            let pk = p - kk;
            if r >= kk {
                let rku = rk as usize;
                let v = at(a, s1 * stride) / at(ndu, (pk + 1) * stride + rku);
                set(a, s2 * stride, v);
                dd = v * at(ndu, rku * stride + pk);
            }
            let j1 = if rk >= -1 { 1usize } else { (-rk) as usize };
            let j2 = if (r as isize) - 1 <= pk as isize {
                kk - 1
            } else {
                p - r
            };
            for j in j1..=j2 {
                let rkj = (rk + j as isize) as usize;
                let v = (at(a, s1 * stride + j) - at(a, s1 * stride + (j - 1)))
                    / at(ndu, (pk + 1) * stride + rkj);
                set(a, s2 * stride + j, v);
                dd = dd + v * at(ndu, rkj * stride + pk);
            }
            if r <= pk {
                let v = (zero - at(a, s1 * stride + (kk - 1))) / at(ndu, (pk + 1) * stride + r);
                set(a, s2 * stride + kk, v);
                dd = dd + v * at(ndu, r * stride + pk);
            }
            set(out, kk * stride + r, dd);
            core::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = p as f64;
    for kk in 1..=du {
        let tf = T::of(f);
        let row = kk * stride;
        for j in 0..=p {
            let v = at(out, row + j) * tf;
            set(out, row + j, v);
        }
        f *= (p - kk) as f64;
    }
}

/// Fast path of [`ders_basis_into`] for `p <= 3` (compact 4-element scratch buffers).
fn ders_basis_into_deg3<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize, out: &mut [T]) {
    const DIM: usize = 4;
    let zero = T::of(0.0);
    let mut ndu = [zero; DIM * DIM];
    let mut left = [zero; DIM];
    let mut right = [zero; DIM];
    let mut a = [zero; 2 * DIM];
    ders_basis_with_scratch(u, k, p, x, d, &mut ndu, &mut left, &mut right, &mut a, out);
}

/// Heap-backed fallback of [`ders_basis_into`] for `p > MAX_STACK_DEG`.
fn ders_basis_into_heap<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize, out: &mut [T]) {
    let stride = p + 1;
    let zero = T::of(0.0);
    let mut ndu = vec![zero; stride * stride];
    let mut left = vec![zero; stride];
    let mut right = vec![zero; stride];
    let mut a = vec![zero; 2 * stride];
    ders_basis_with_scratch(u, k, p, x, d, &mut ndu, &mut left, &mut right, &mut a, out);
}

/// Computes `ders[r * (p + 1) + j]` for `0 <= r <= d`, `0 <= j <= p` into `out` (which must
/// have length at least `(d + 1) * (p + 1)`), using stack buffers for `p <= MAX_STACK_DEG`.
pub(crate) fn ders_basis_into<T: GnScalar>(
    u: &[f64],
    k: usize,
    p: usize,
    x: T,
    d: usize,
    out: &mut [T],
) {
    let stride = p + 1;
    let total = (d + 1) * stride;
    let zero = T::of(0.0);
    if let Some(slice) = out.get_mut(..total) {
        slice.fill(zero);
    } else {
        out.fill(zero);
    }
    if p <= 3 {
        ders_basis_into_deg3(u, k, p, x, d, out);
        return;
    }
    if p > MAX_STACK_DEG {
        ders_basis_into_heap(u, k, p, x, d, out);
        return;
    }
    let mut ndu = [zero; MAX_STACK_DIM * MAX_STACK_DIM];
    let mut left = [zero; MAX_STACK_DIM];
    let mut right = [zero; MAX_STACK_DIM];
    let mut a = [zero; 2 * MAX_STACK_DIM];
    ders_basis_with_scratch(u, k, p, x, d, &mut ndu, &mut left, &mut right, &mut a, out);
}

/// The outward-rounded reciprocal [`Ivl`] division multiplies by, `None` where the divisor
/// reaches 0 (the quotient is then the whole line).
#[inline]
fn ivl_reciprocal(d: Ivl) -> Option<Ivl> {
    (d.lo > 0.0 || d.hi < 0.0).then(|| Ivl::checked(1.0 / d.hi, 1.0 / d.lo))
}

/// `num / d` from [`ivl_reciprocal`] of `d`, bit for bit what [`Ivl`]'s division gives.
#[inline]
fn ivl_mul_recip(num: Ivl, inv: Option<Ivl>) -> Ivl {
    match inv {
        Some(r) => num * r,
        None => Ivl::whole(),
    }
}

/// [`ders_basis_with_scratch`] over intervals, each knot-span denominator's reciprocal
/// (`inv`, of `ndu`'s layout) formed once where the recurrence divides by it `d + 1` times:
/// the same bits with far fewer divisions and widenings.
#[inline]
#[allow(clippy::too_many_arguments)]
fn ders_basis_ivl_with_scratch(
    u: &[f64],
    k: usize,
    p: usize,
    x: Ivl,
    d: usize,
    ndu: &mut [Ivl],
    inv: &mut [Option<Ivl>],
    left: &mut [Ivl],
    right: &mut [Ivl],
    a: &mut [Ivl],
    out: &mut [Ivl],
) {
    let stride = p + 1;
    let ki = k as isize;
    let at = |s: &[Ivl], idx: usize| s.get(idx).copied().unwrap_or(IZ);
    // (a denominator outside the table reads 0, as `ndu` does: no reciprocal)
    let inv_at = |s: &[Option<Ivl>], idx: usize| s.get(idx).copied().flatten();
    let set = |s: &mut [Ivl], idx: usize, v: Ivl| {
        if let Some(slot) = s.get_mut(idx) {
            *slot = v;
        }
    };
    set(ndu, 0, Ivl::from(1.0));
    for j in 1..=p {
        let ji = j as isize;
        set(left, j, x - Ivl::from(knot(u, ki + 1 - ji)));
        set(right, j, Ivl::from(knot(u, ki + ji)) - x);
        let mut saved = IZ;
        for r in 0..j {
            let ri = r as isize;
            // the knots are exact: their difference is rounded outward, never as a double
            // first (#2559)
            let denom = Ivl::from(knot(u, ki + ri + 1)) - Ivl::from(knot(u, ki + 1 - ji + ri));
            set(ndu, j * stride + r, denom);
            let recip = ivl_reciprocal(denom);
            if let Some(slot) = inv.get_mut(j * stride + r) {
                *slot = recip;
            }
            let temp = ivl_mul_recip(at(ndu, r * stride + (j - 1)), recip);
            set(ndu, r * stride + j, saved + at(right, r + 1) * temp);
            saved = at(left, j - r) * temp;
        }
        set(ndu, j * stride + j, saved);
    }
    for j in 0..=p {
        set(out, j, at(ndu, j * stride + p));
    }
    let du = d.min(p);
    for r in 0..=p {
        let (mut s1, mut s2) = (0usize, 1usize);
        set(a, 0, Ivl::from(1.0));
        for kk in 1..=du {
            let mut dd = IZ;
            let rk = r as isize - kk as isize;
            let pk = p - kk;
            if r >= kk {
                let rku = rk as usize;
                let v = ivl_mul_recip(at(a, s1 * stride), inv_at(inv, (pk + 1) * stride + rku));
                set(a, s2 * stride, v);
                dd = v * at(ndu, rku * stride + pk);
            }
            let j1 = if rk >= -1 { 1usize } else { (-rk) as usize };
            let j2 = if (r as isize) - 1 <= pk as isize {
                kk - 1
            } else {
                p - r
            };
            for j in j1..=j2 {
                let rkj = (rk + j as isize) as usize;
                let v = ivl_mul_recip(
                    at(a, s1 * stride + j) - at(a, s1 * stride + (j - 1)),
                    inv_at(inv, (pk + 1) * stride + rkj),
                );
                set(a, s2 * stride + j, v);
                dd = dd + v * at(ndu, rkj * stride + pk);
            }
            if r <= pk {
                let v = ivl_mul_recip(
                    IZ - at(a, s1 * stride + (kk - 1)),
                    inv_at(inv, (pk + 1) * stride + r),
                );
                set(a, s2 * stride + kk, v);
                dd = dd + v * at(ndu, r * stride + pk);
            }
            set(out, kk * stride + r, dd);
            core::mem::swap(&mut s1, &mut s2);
        }
    }
    let mut f = p as f64;
    for kk in 1..=du {
        let tf = Ivl::from(f);
        let row = kk * stride;
        for j in 0..=p {
            let v = at(out, row + j) * tf;
            set(out, row + j, v);
        }
        f *= (p - kk) as f64;
    }
}

/// [`ders_basis_into`] over intervals through [`ders_basis_ivl_with_scratch`]: the same bits.
pub(crate) fn ders_basis_ivl_into_slice(
    u: &[f64],
    k: usize,
    p: usize,
    x: Ivl,
    d: usize,
    out: &mut [Ivl],
) {
    const DIM: usize = 4;
    let stride = p + 1;
    let total = (d + 1) * stride;
    if let Some(slice) = out.get_mut(..total) {
        slice.fill(IZ);
    } else {
        out.fill(IZ);
    }
    if p < DIM {
        let (mut ndu, mut inv) = ([IZ; DIM * DIM], [None; DIM * DIM]);
        let (mut left, mut right, mut a) = ([IZ; DIM], [IZ; DIM], [IZ; 2 * DIM]);
        ders_basis_ivl_with_scratch(
            u, k, p, x, d, &mut ndu, &mut inv, &mut left, &mut right, &mut a, out,
        );
    } else if p <= MAX_STACK_DEG {
        let mut ndu = [IZ; MAX_STACK_DIM * MAX_STACK_DIM];
        let mut inv = [None; MAX_STACK_DIM * MAX_STACK_DIM];
        let (mut left, mut right) = ([IZ; MAX_STACK_DIM], [IZ; MAX_STACK_DIM]);
        let mut a = [IZ; 2 * MAX_STACK_DIM];
        ders_basis_ivl_with_scratch(
            u, k, p, x, d, &mut ndu, &mut inv, &mut left, &mut right, &mut a, out,
        );
    } else {
        let (mut ndu, mut inv) = (vec![IZ; stride * stride], vec![None; stride * stride]);
        let (mut left, mut right) = (vec![IZ; stride], vec![IZ; stride]);
        let mut a = vec![IZ; 2 * stride];
        ders_basis_ivl_with_scratch(
            u, k, p, x, d, &mut ndu, &mut inv, &mut left, &mut right, &mut a, out,
        );
    }
}

/// Flat matrix version of the station's `ders_basis`, returning `ders.at(r, j)` for
/// `0 <= r <= d`, `0 <= j <= p` without allocating a `Vec<Vec<T>>`.
#[must_use]
pub fn ders_basis_flat<T: GnScalar>(u: &[f64], k: usize, p: usize, x: T, d: usize) -> Mat<T> {
    let mut ders = Mat::zeros(d + 1, p + 1);
    ders_basis_into(u, k, p, x, d, &mut ders.data);
    ders
}

/// `sm_NurbsCurve`: a NURBS curve's data (the leader), as the station's `Nurbs`.
#[derive(Clone, Debug, PartialEq)]
pub struct NurbsCurve {
    /// The degree.
    pub p: usize,
    /// The number of control points.
    pub n: usize,
    /// The full knot vector.
    pub u: Vec<f64>,
    /// The homogeneous control points `(x w, y w, z w, w)`.
    pub pw: Vec<f64>,
}

impl NurbsCurve {
    /// `sm_NurbsCurveOf`: the data of a B-spline curve.
    ///
    /// # Errors
    ///
    /// `SM_ERR` when the curve has no NURB, its degree, knots and control points do not
    /// agree, or a weight is not positive.
    pub fn of(c: &BSplineCurve) -> Result<Self> {
        let (knots, mult) = c.knots(None)?;
        let (cps, ws) = c.control_polygon()?;
        let p = c.degree()?;
        let n = cps.len();
        let mut u = Vec::new();
        for (&k, &m) in knots.iter().zip(&mult) {
            for _ in 0..m {
                u.push(k);
            }
        }
        // "SmGnSectionFSG: the centre line's NURBS data do not agree"
        if p < 1 {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionUnsupported(SectionLimit::DegreeBelowOne),
            ));
        }
        if u.len() != n + p + 1 {
            return Err(SolidError::blend(
                OP,
                BlendFailure::Defect {
                    why: "the curve's knots do not number its control points plus its order: \
                          a B-spline curve the kernel holds keeps the two consistent",
                },
            ));
        }
        let rational = ws.len() == cps.len();
        let mut pw = Vec::new();
        for (i, cp) in cps.iter().enumerate() {
            let w = if rational {
                ws.get(i).copied().unwrap_or(f64::NAN)
            } else {
                1.0
            };
            let positive = w > 0.0;
            if !positive {
                return Err(SolidError::blend(
                    OP,
                    BlendFailure::SectionUnsupported(SectionLimit::CurveWeightNotPositive),
                ));
            }
            pw.extend_from_slice(&[cp.x * w, cp.y * w, cp.z * w, w]);
        }
        Ok(Self { p, n, u, pw })
    }
}

/// `sm_CurveDerivsOver`: the derivatives `D[0..=ld]` of the curve's polynomial piece
/// `piece` (the span of the knots it starts at; `None`: each piece `s` covers) for every
/// parameter in `s`, enclosed (hulled over the pieces).
///
/// # Errors
///
/// `SM_ERR` when no piece covers `s`.
pub fn curve_derivs_over(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
) -> Result<Vec<V3<Ivl>>> {
    derivs_over(cn, s, ld, piece, CurveShift::None)
}

/// [`curve_derivs_over`] of the curve moved by `−about`: the derivatives of `C − about`,
/// the homogeneous curve's point derivatives taken less `about` times the weight's, in
/// intervals, before the quotient. The derivatives of order above 0 are those of `C`;
/// enclosed about a point near `s` they are far narrower where the weights vary (the
/// quotient's `w_i C` terms are of the size of `C − about`, not of `C`'s distance from the
/// origin), as [`nurbs_partials_over_piece_about`](crate::geom::nurbs_enclosure::nurbs_partials_over_piece_about) encloses a surface's partials.
///
/// # Errors
///
/// As [`curve_derivs_over`].
pub fn curve_derivs_over_about(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
    about: [f64; 3],
) -> Result<Vec<V3<Ivl>>> {
    derivs_over(cn, s, ld, piece, CurveShift::About(about))
}

/// [`curve_derivs_over`], the rational quotient on each non-degenerate piece taken about the
/// curve's point at the piece's middle `o` and added back to `D[0]` (`(C − o) + o`), with no
/// extra basis evaluation. On a rational curve far from the origin every derivative is far
/// narrower than from the origin (as the certificate's `nurbs_partials_within_span_centred` centres a
/// surface's partials); a single-point interval (`a == b`), or a piece where `o` is not
/// finite, is enclosed identically to [`curve_derivs_over`].
///
/// # Errors
///
/// As [`curve_derivs_over`].
pub fn curve_derivs_over_centred(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
) -> Result<Vec<V3<Ivl>>> {
    derivs_over(cn, s, ld, piece, CurveShift::Middle)
}

/// Enclose the curve on a closed subinterval by its restricted Bernstein controls.
/// Each knot piece is converted from its homogeneous Taylor polynomial to Bernstein
/// form using interval arithmetic. Positive restricted weights make its Euclidean
/// curve a convex combination of those controls. Refuse nonpositive weights or a
/// span outside the knots; no sampling is used.
pub fn curve_control_box(cn: &NurbsCurve, s: Ivl) -> Option<V3<Ivl>> {
    if cn.p > solidcore_nurbs::MAX_SPLINE_DEGREE
        || cn.n <= cn.p
        || cn.n.checked_mul(4) != Some(cn.pw.len())
        || cn.n.checked_add(cn.p)?.checked_add(1)? != cn.u.len()
        || cn.u.iter().chain(&cn.pw).any(|x| !x.is_finite())
        || cn.u.windows(2).any(|pair| matches!(pair, [a, b] if a > b))
        || !s.lo.is_finite()
        || !s.hi.is_finite()
    {
        return None;
    }
    if cn
        .pw
        .chunks_exact(4)
        .any(|c| c.get(3).is_none_or(|w| !w.is_finite() || *w <= 0.0))
    {
        return None;
    }
    let cuts = crate::geom::nurbs_enclosure::knot_cuts(&cn.u, cn.p, cn.n, s.lo, s.hi, 0).ok()?;
    let mut out = None;
    for (a, b, k) in cuts {
        let basis = ders_basis_flat(&cn.u, k, cn.p, Ivl::from(a), cn.p);
        let mut derivatives = Vec::new();
        for d in 0..=cn.p {
            let mut h = [IZ; 4];
            for i in 0..=cn.p {
                let control = k.checked_add(i)?.checked_sub(cn.p)?.checked_mul(4)?;
                let coefficient = basis.at(d as isize, i as isize);
                for (axis, value) in h.iter_mut().enumerate() {
                    *value =
                        *value + coefficient * Ivl::from(*cn.pw.get(control.checked_add(axis)?)?);
                }
            }
            derivatives.push(h);
        }
        for j in 0..=cn.p {
            let mut h = [IZ; 4];
            let mut factor = Ivl::from(1.0);
            for (d, derivative) in derivatives.iter().take(j + 1).enumerate() {
                if d > 0 {
                    factor = factor * (Ivl::from(b) - Ivl::from(a)) * Ivl::from((j + 1 - d) as f64)
                        / Ivl::from((cn.p + 1 - d) as f64)
                        / Ivl::from(d as f64);
                }
                for (value, term) in h.iter_mut().zip(derivative) {
                    *value = *value + factor * *term;
                }
            }
            let [x, y, z, w] = h;
            if w.lo <= 0.0 || !w.lo.is_finite() || !w.hi.is_finite() {
                return None;
            }
            let point = V3 {
                x: x / w,
                y: y / w,
                z: z / w,
            };
            out = Some(match out {
                None => point,
                Some(previous) => v_hull(previous, point),
            });
        }
    }
    out
}

/// The point the rational quotient of [`derivs_over`] is taken about.
#[derive(Clone, Copy)]
enum CurveShift {
    /// The origin: the derivatives of `C`.
    None,
    /// `about`: the derivatives of `C − about` ([`curve_derivs_over_about`]).
    About([f64; 3]),
    /// Each non-degenerate piece's midpoint `o`, added back to `D[0]`
    /// ([`curve_derivs_over_centred`]).
    Middle,
}

/// Evaluates one span `[a, b]` of [`derivs_over`] using caller-supplied scratch slices
/// (`nb` of len >= `(p+1)^2`, `am`/`wm`/`steps` >= `p+1`, `av`/`wv`/`cv` >= `ld+1`).
#[allow(clippy::too_many_arguments)]
fn derivs_over_span_with_scratch(
    cn: &NurbsCurve,
    k: usize,
    a: f64,
    b: f64,
    ld: usize,
    shift: CurveShift,
    nb: &mut [Ivl],
    am: &mut [V3<Ivl>],
    wm: &mut [Ivl],
    av: &mut [V3<Ivl>],
    wv: &mut [Ivl],
    cv: &mut [V3<Ivl>],
    steps: &mut [Ivl],
    rd: &mut [V3<Ivl>],
    first: &mut bool,
) {
    let p = cn.p;
    let stride = p + 1;
    // the homogeneous curve is a polynomial of degree p on the span: its derivatives
    // over [a, b] are its Taylor polynomials at the middle m, from exact point
    // derivatives (rounding only)
    let m = 0.5 * (a + b);
    ders_basis_ivl_into_slice(&cn.u, k, p, Ivl::from(m), p, nb);
    for d in 0..=p {
        let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
        let row = d * stride;
        for j in 0..=p {
            // k >= p (sm_Span)
            let li = 4 * (k + j - p);
            let nj = nb.get(row + j).copied().unwrap_or(IZ);
            let weight = pw_at(&cn.pw, li + 3);
            let coordinate = |axis: usize| {
                let value = Ivl::from(pw_at(&cn.pw, li + axis));
                match shift {
                    // Subtract before summing derivatives. At collapsed
                    // polynomial endpoints this preserves the exact zero
                    // controls instead of subtracting two wide sums.
                    CurveShift::About(o) => {
                        let origin = Ivl::from(o.get(axis).copied().unwrap_or(f64::NAN));
                        value
                            - if weight == 1.0 {
                                origin
                            } else {
                                origin * Ivl::from(weight)
                            }
                    }
                    _ => value,
                }
            };
            x = x + nj * coordinate(0);
            y = y + nj * coordinate(1);
            z = z + nj * coordinate(2);
            w = w + nj * Ivl::from(weight);
        }
        if let (Some(ad), Some(wd)) = (am.get_mut(d), wm.get_mut(d)) {
            *ad = V3 { x, y, z };
            *wd = w;
        }
    }
    let (about, add_back) = match shift {
        CurveShift::None | CurveShift::About(_) => (None, false),
        CurveShift::Middle if a == b => (None, false),
        CurveShift::Middle => {
            // The curve's point at the piece's middle, as doubles: any finite point is
            // sound, and this makes C − o smallest over [a, b].
            let a0 = at1(am, 0, VZ);
            let w0 = at1(wm, 0, IZ).mid();
            let o = [a0.x.mid() / w0, a0.y.mid() / w0, a0.z.mid() / w0];
            let finite = o.iter().all(|x| x.is_finite());
            (finite.then_some(o), finite)
        }
    };
    if let Some([ox, oy, oz]) = about {
        for (ad, &w) in am.iter_mut().zip(wm.iter()).take(stride) {
            // (A − o w): the homogeneous form of C − o
            ad.x = ad.x - Ivl::from(ox) * w;
            ad.y = ad.y - Ivl::from(oy) * w;
            ad.z = ad.z - Ivl::from(oz) * w;
        }
    }
    let dt = Ivl::new(a, b) - Ivl::from(m);
    // `dt^s / s!` for `s = 0..=p`, formed once for the span's every order `d` (`s = j - d`)
    let (mut pwr, mut f) = (Ivl::from(1.0), 1.0_f64);
    for (s, slot) in steps.iter_mut().take(stride).enumerate() {
        if s > 0 {
            pwr = pwr * dt;
            f *= s as f64;
        }
        *slot = pwr * (Ivl::from(1.0) / Ivl::from(f));
    }
    for d in 0..=ld {
        let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
        for j in d..=p {
            let c = steps.get(j - d).copied().unwrap_or(IZ);
            let aj = at1(am, j, VZ);
            x = x + aj.x * c;
            y = y + aj.y * c;
            z = z + aj.z * c;
            w = w + at1(wm, j, IZ) * c;
        }
        if let (Some(ad), Some(wd)) = (av.get_mut(d), wv.get_mut(d)) {
            *ad = V3 { x, y, z };
            *wd = w;
        }
    }
    let inv_w0 = ivl_reciprocal(at1(wv, 0, IZ));
    for d in 0..=ld {
        let mut v = at1(av, d, VZ);
        let mut c = 1.0_f64;
        for i in 1..=d {
            c = c * (d - i + 1) as f64 / i as f64;
            let cwi = Ivl::from(c) * at1(wv, i, IZ);
            let cdi = at1(cv, d - i, VZ);
            v.x = v.x - cwi * cdi.x;
            v.y = v.y - cwi * cdi.y;
            v.z = v.z - cwi * cdi.z;
        }
        if let Some(cd) = cv.get_mut(d) {
            *cd = V3 {
                x: ivl_mul_recip(v.x, inv_w0),
                y: ivl_mul_recip(v.y, inv_w0),
                z: ivl_mul_recip(v.z, inv_w0),
            };
        }
    }
    if let (true, Some([ox, oy, oz])) = (add_back, about) {
        // C = (C − o) + o, rounded outward
        if let Some(c0) = cv.first_mut() {
            c0.x = c0.x + Ivl::from(ox);
            c0.y = c0.y + Ivl::from(oy);
            c0.z = c0.z + Ivl::from(oz);
        }
    }
    for (r, c) in rd.iter_mut().zip(cv.iter().take(ld + 1)) {
        if *first {
            *r = *c;
        } else {
            *r = v_hull(*r, *c);
        }
    }
    *first = false;
}

/// [`curve_derivs_over`], the quotient taken about the point `shift` names.
fn derivs_over(
    cn: &NurbsCurve,
    s: Ivl,
    ld: usize,
    piece: Option<usize>,
    shift: CurveShift,
) -> Result<Vec<V3<Ivl>>> {
    let k0 = piece.unwrap_or_else(|| span(&cn.u, cn.p, cn.n, s.lo));
    let k1 = piece.unwrap_or_else(|| span(&cn.u, cn.p, cn.n, s.hi));
    let fixed = piece.is_some();
    let p = cn.p;
    // The part of span `k` that `s` covers, `None` where it covers none of it.
    let covered = |k: usize| -> Option<(f64, f64)> {
        let ki = k as isize;
        let has_span = knot(&cn.u, ki) < knot(&cn.u, ki + 1);
        if !has_span {
            return None; // a knot repeated: no span
        }
        let a = if k == p || fixed {
            s.lo
        } else {
            cmax(s.lo, knot(&cn.u, ki))
        };
        let b = if k + 1 == cn.n || fixed {
            s.hi
        } else {
            cmin(s.hi, knot(&cn.u, ki + 1))
        };
        // an interval that ends on a knot is the span it lies in, not also the next one's
        // end point
        (!(a > b || (a == b && s.lo < s.hi))).then_some((a, b))
    };
    // No span covered: refused before any scratch is sized from the curve's degree (a curve's
    // fields are public, so its degree is checked only for the spans it has).
    if !(k0..=k1).any(|k| covered(k).is_some()) {
        return Err(SolidError::blend(
            OP,
            BlendFailure::SectionDegenerate(SectionDegeneracy::NoSpanCoversInterval),
        ));
    }
    let past_scratch = || {
        SolidError::blend(
            OP,
            BlendFailure::Defect {
                why:
                    "the curve's degree or the derivative order is past what its scratch can hold: \
                      a B-spline curve the kernel holds has more control points than its degree",
            },
        )
    };
    let sizes = p
        .checked_add(1)
        .and_then(|stride| Some((stride, stride.checked_mul(stride)?, ld.checked_add(1)?)));
    let (stride, table, orders) = sizes.ok_or_else(past_scratch)?;
    let mut first = true;
    let mut rd = filled(orders, VZ).ok_or_else(past_scratch)?;

    let mut run_spans = |nb: &mut [Ivl],
                         am: &mut [V3<Ivl>],
                         wm: &mut [Ivl],
                         av: &mut [V3<Ivl>],
                         wv: &mut [Ivl],
                         cv: &mut [V3<Ivl>],
                         steps: &mut [Ivl]| {
        for k in k0..=k1 {
            let Some((a, b)) = covered(k) else {
                continue;
            };
            derivs_over_span_with_scratch(
                cn, k, a, b, ld, shift, nb, am, wm, av, wv, cv, steps, &mut rd, &mut first,
            );
        }
    };

    if p <= 3 && ld <= 3 {
        const DIM: usize = 4;
        let mut nb = [IZ; DIM * DIM];
        let mut am = [VZ; DIM];
        let mut wm = [IZ; DIM];
        let mut av = [VZ; DIM];
        let mut wv = [IZ; DIM];
        let mut cv = [VZ; DIM];
        let mut steps = [IZ; DIM];
        run_spans(
            &mut nb, &mut am, &mut wm, &mut av, &mut wv, &mut cv, &mut steps,
        );
    } else if p <= MAX_STACK_DEG && ld <= MAX_STACK_DEG {
        let mut nb = [IZ; MAX_STACK_DIM * MAX_STACK_DIM];
        let mut am = [VZ; MAX_STACK_DIM];
        let mut wm = [IZ; MAX_STACK_DIM];
        let mut av = [VZ; MAX_STACK_DIM];
        let mut wv = [IZ; MAX_STACK_DIM];
        let mut cv = [VZ; MAX_STACK_DIM];
        let mut steps = [IZ; MAX_STACK_DIM];
        run_spans(
            &mut nb, &mut am, &mut wm, &mut av, &mut wv, &mut cv, &mut steps,
        );
    } else {
        let mut nb = filled(table, IZ).ok_or_else(past_scratch)?;
        let mut am = filled(stride, VZ).ok_or_else(past_scratch)?;
        let mut wm = filled(stride, IZ).ok_or_else(past_scratch)?;
        let mut av = filled(orders, VZ).ok_or_else(past_scratch)?;
        let mut wv = filled(orders, IZ).ok_or_else(past_scratch)?;
        let mut cv = filled(orders, VZ).ok_or_else(past_scratch)?;
        let mut steps = filled(stride, IZ).ok_or_else(past_scratch)?;
        run_spans(
            &mut nb, &mut am, &mut wm, &mut av, &mut wv, &mut cv, &mut steps,
        );
    }
    Ok(rd)
}

/// `n` copies of `x`, `None` where no allocation holds them (a curve's fields are public, so
/// its degree and the order asked for can be any number).
fn filled<T: Copy>(n: usize, x: T) -> Option<Vec<T>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n).ok()?;
    v.resize(n, x);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ders_basis_into_and_derivs_over_cover_deg3_stack_and_heap_paths() {
        // Test degrees 1, 2, 3 (deg-3 stack), 5 (deg-8 stack), and 9 (heap fallback).
        for p in [1usize, 2, 3, 5, 9] {
            let n = p + 2;
            let mut u = vec![0.0; p + 1];
            u.push(0.5);
            u.extend(std::iter::repeat_n(1.0, p + 1));
            let k = span(&u, p, n, 0.25);
            let x = Ivl::from(0.25);
            let d = p.min(3);
            let flat = ders_basis_flat(&u, k, p, x, d);
            let mut heap_out = vec![IZ; (d + 1) * (p + 1)];
            ders_basis_into_heap(&u, k, p, x, d, &mut heap_out);
            assert_eq!(flat.data.len(), heap_out.len());
            for (a, b) in flat.data.iter().zip(&heap_out) {
                assert_eq!(a.lo.to_bits(), b.lo.to_bits(), "p={p}");
                assert_eq!(a.hi.to_bits(), b.hi.to_bits(), "p={p}");
            }
            // Partition of unity for 0th derivatives.
            let sum: Ivl = (0..=p).fold(IZ, |acc, j| acc + flat.at(0, j as isize));
            assert!(sum.lo <= 1.0 && 1.0 <= sum.hi, "p={p}, sum={sum:?}");

            // Check curve_derivs_over on a straight rational curve of degree `p`.
            let mut pw = Vec::new();
            for i in 0..n {
                let t = (i as f64) / ((n - 1) as f64);
                let w = if i % 2 == 1 { 1.25 } else { 1.0 };
                pw.extend_from_slice(&[t * w, 2.0 * t * w, -0.5 * t * w, w]);
            }
            let cn = NurbsCurve { p, n, u, pw };
            let ds = curve_derivs_over(&cn, Ivl::new(0.1, 0.4), d, None).unwrap();
            assert_eq!(ds.len(), d + 1);
            assert!(ds[0].x.is_finite() && ds[1].x.lo > 0.0);
            let centred = curve_derivs_over_centred(&cn, Ivl::new(0.1, 0.4), d, None).unwrap();
            assert_eq!(centred.len(), d + 1);
            assert!(centred[0].x.is_finite() && centred[1].x.lo > 0.0);
        }
    }

    /// The interval basis multiplies by reciprocals formed once; the shared recurrence divides
    /// each time. Their bits agree, a reciprocal not formed (a divisor reaching 0) included.
    #[test]
    fn interval_ders_basis_matches_the_shared_recurrence_bit_for_bit() {
        // (degrees 1 to 3 and 4 to 8 on the stack, 9 on the heap)
        for p in [1_usize, 2, 3, 5, 7, 8, 9] {
            let n = p + 3;
            let mut u = vec![0.0; p + 1];
            for i in 1..(n - p) {
                u.push(i as f64 / (n - p) as f64);
            }
            u.extend(std::iter::repeat_n(1.0, p + 1));
            for &t in &[0.125, 0.4, 0.73, 0.99] {
                let sp = span(&u, p, n, t);
                let expected = ders_basis_flat(&u, sp, p, Ivl::from(t), p);
                let mut got_ivl = vec![IZ; (p + 1) * (p + 1)];
                ders_basis_ivl_into_slice(&u, sp, p, Ivl::from(t), p, &mut got_ivl);
                for (a, b) in got_ivl.iter().zip(&expected.data) {
                    assert_eq!(a.lo.to_bits(), b.lo.to_bits(), "ivl p={p} t={t}");
                    assert_eq!(a.hi.to_bits(), b.hi.to_bits(), "ivl p={p} t={t}");
                }
            }
        }
    }

    /// [`derivs_over`] as it was before it kept its reciprocals and Taylor steps: every quotient a
    /// division, every step formed for each order, every buffer allocated.
    fn reference_derivs_over(
        cn: &NurbsCurve,
        s: Ivl,
        ld: usize,
        piece: Option<usize>,
        shift: CurveShift,
    ) -> Result<Vec<V3<Ivl>>> {
        let k0 = piece.unwrap_or_else(|| span(&cn.u, cn.p, cn.n, s.lo));
        let k1 = piece.unwrap_or_else(|| span(&cn.u, cn.p, cn.n, s.hi));
        let fixed = piece.is_some();
        let p = cn.p;
        let mut first = true;
        let mut rd = vec![VZ; ld + 1];
        for k in k0..=k1 {
            let ki = k as isize;
            let has_span = knot(&cn.u, ki) < knot(&cn.u, ki + 1);
            if !has_span {
                continue; // a knot repeated: no span
            }
            let a = if k == p || fixed {
                s.lo
            } else {
                cmax(s.lo, knot(&cn.u, ki))
            };
            let b = if k + 1 == cn.n || fixed {
                s.hi
            } else {
                cmin(s.hi, knot(&cn.u, ki + 1))
            };
            // an interval that ends on a knot is the span it lies in, not also the next one's
            // end point
            if a > b || (a == b && s.lo < s.hi) {
                continue;
            }
            // the homogeneous curve is a polynomial of degree p on the span: its derivatives
            // over [a, b] are its Taylor polynomials at the middle m, from exact point
            // derivatives (rounding only)
            let m = 0.5 * (a + b);
            let nb = ders_basis_flat(&cn.u, k, p, Ivl::from(m), p);
            let mut am = vec![VZ; p + 1];
            let mut wm = vec![IZ; p + 1];
            for d in 0..=p {
                let (mut x, mut y, mut z, mut w) = (IZ, IZ, IZ, IZ);
                for j in 0..=p {
                    // k >= p (sm_Span)
                    let li = 4 * (k + j - p);
                    let nj = nb.at(d as isize, j as isize);
                    let weight = pw_at(&cn.pw, li + 3);
                    let coordinate = |axis: usize| {
                        let value = Ivl::from(pw_at(&cn.pw, li + axis));
                        match shift {
                            // Subtract before summing derivatives. At collapsed
                            // polynomial endpoints this preserves the exact zero
                            // controls instead of subtracting two wide sums.
                            CurveShift::About(o) => {
                                let origin = Ivl::from(o.get(axis).copied().unwrap_or(f64::NAN));
                                value
                                    - if weight == 1.0 {
                                        origin
                                    } else {
                                        origin * Ivl::from(weight)
                                    }
                            }
                            _ => value,
                        }
                    };
                    x = x + nj * coordinate(0);
                    y = y + nj * coordinate(1);
                    z = z + nj * coordinate(2);
                    w = w + nj * Ivl::from(weight);
                }
                if let (Some(ad), Some(wd)) = (am.get_mut(d), wm.get_mut(d)) {
                    *ad = V3 { x, y, z };
                    *wd = w;
                }
            }
            let (about, add_back) = match shift {
                CurveShift::None | CurveShift::About(_) => (None, false),
                CurveShift::Middle if a == b => (None, false),
                CurveShift::Middle => {
                    // The curve's point at the piece's middle, as doubles: any finite point is
                    // sound, and this makes C − o smallest over [a, b].
                    let a0 = at1(&am, 0, VZ);
                    let w0 = at1(&wm, 0, IZ).mid();
                    let o = [a0.x.mid() / w0, a0.y.mid() / w0, a0.z.mid() / w0];
                    let finite = o.iter().all(|x| x.is_finite());
                    (finite.then_some(o), finite)
                }
            };
            if let Some([ox, oy, oz]) = about {
                for (ad, &w) in am.iter_mut().zip(&wm) {
                    // (A − o w): the homogeneous form of C − o
                    ad.x = ad.x - Ivl::from(ox) * w;
                    ad.y = ad.y - Ivl::from(oy) * w;
                    ad.z = ad.z - Ivl::from(oz) * w;
                }
            }
            let dt = Ivl::new(a, b) - Ivl::from(m);
            let mut av = vec![VZ; ld + 1];
            let mut wv = vec![IZ; ld + 1];
            for d in 0..=ld {
                let (mut x, mut y, mut z, mut w, mut pwr) = (IZ, IZ, IZ, IZ, Ivl::from(1.0));
                let mut f = 1.0_f64;
                for j in d..=p {
                    if j > d {
                        pwr = pwr * dt;
                        f *= (j - d) as f64;
                    }
                    let c = pwr * (Ivl::from(1.0) / Ivl::from(f));
                    let aj = at1(&am, j, VZ);
                    x = x + aj.x * c;
                    y = y + aj.y * c;
                    z = z + aj.z * c;
                    w = w + at1(&wm, j, IZ) * c;
                }
                if let (Some(ad), Some(wd)) = (av.get_mut(d), wv.get_mut(d)) {
                    *ad = V3 { x, y, z };
                    *wd = w;
                }
            }
            let w0 = at1(&wv, 0, IZ);
            let mut cv = vec![VZ; ld + 1];
            for d in 0..=ld {
                let mut v = at1(&av, d, VZ);
                let mut c = 1.0_f64;
                for i in 1..=d {
                    c = c * (d - i + 1) as f64 / i as f64;
                    let wi = at1(&wv, i, IZ);
                    let cdi = at1(&cv, d - i, VZ);
                    v.x = v.x - Ivl::from(c) * wi * cdi.x;
                    v.y = v.y - Ivl::from(c) * wi * cdi.y;
                    v.z = v.z - Ivl::from(c) * wi * cdi.z;
                }
                if let Some(cd) = cv.get_mut(d) {
                    *cd = V3 {
                        x: v.x / w0,
                        y: v.y / w0,
                        z: v.z / w0,
                    };
                }
            }
            if let (true, Some([ox, oy, oz])) = (add_back, about) {
                // C = (C − o) + o, rounded outward
                if let Some(c0) = cv.first_mut() {
                    c0.x = c0.x + Ivl::from(ox);
                    c0.y = c0.y + Ivl::from(oy);
                    c0.z = c0.z + Ivl::from(oz);
                }
            }
            for (r, c) in rd.iter_mut().zip(&cv) {
                if first {
                    *r = *c;
                } else {
                    *r = v_hull(*r, *c);
                }
            }
            first = false;
        }
        if first {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SectionDegenerate(SectionDegeneracy::NoSpanCoversInterval),
            ));
        }
        Ok(rd)
    }

    /// The kept reciprocals of the knot spans and of the weight, the Taylor steps formed once and
    /// the shared `c w_i` leave every bound's bits: rational curves of degrees on both sides of
    /// each scratch size, orders 0 to 3, each shift, over intervals inside a span, across a knot,
    /// at a point and on a fixed piece.
    #[test]
    fn derivs_over_matches_the_loop_that_divides_each_time_bit_for_bit() {
        for p in [1_usize, 2, 3, 4, 7, 8, 9, 10] {
            let n = p + 3;
            let mut u = vec![0.0; p + 1];
            u.extend([0.3, 0.55]);
            u.extend(std::iter::repeat_n(1.0, p + 1));
            let mut pw = Vec::new();
            for i in 0..n {
                let t = i as f64 / (n - 1) as f64;
                let w = [1.0, 0.75, 1.3][i % 3];
                pw.extend([(3.0 * t - 1.0) * w, t * t * w, (0.2 - 0.7 * t) * w, w]);
            }
            let cn = NurbsCurve { p, n, u, pw };
            let cases = [
                (Ivl::new(0.35, 0.5), None),
                (Ivl::new(0.2, 0.7), None),
                (Ivl::from(0.55), None),
                (Ivl::new(0.25, 0.4), Some(p + 1)),
            ];
            let shifts = [
                CurveShift::None,
                CurveShift::About([0.4, 0.2, 0.1]),
                CurveShift::Middle,
            ];
            for (s, piece) in cases {
                for (which, &shift) in shifts.iter().enumerate() {
                    for ld in 0..=3 {
                        let got = derivs_over(&cn, s, ld, piece, shift).unwrap();
                        let want = reference_derivs_over(&cn, s, ld, piece, shift).unwrap();
                        assert_eq!(got.len(), want.len());
                        for (order, (g, w)) in got.iter().zip(&want).enumerate() {
                            for (g, w) in [(g.x, w.x), (g.y, w.y), (g.z, w.z)] {
                                assert!(g.is_finite());
                                assert_eq!(
                                    (g.lo.to_bits(), g.hi.to_bits()),
                                    (w.lo.to_bits(), w.hi.to_bits()),
                                    "p={p} {s:?} {piece:?} shift {which} ld={ld} order {order}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn stack_and_heap_derivs_over_cover_exact_points() {
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::CPoint;
        let about = [0.4, 0.2, 0.1];
        let hull_slice = |vals: &[f64]| -> Ivl {
            let mut lo = f64::INFINITY;
            let mut hi = f64::NEG_INFINITY;
            for &v in vals {
                lo = lo.min(v);
                hi = hi.max(v);
            }
            Ivl::new(lo, hi)
        };
        let samples = [0.2, 0.3, 0.45, 0.5, 0.55, 0.65, 0.7];
        for p in [1_usize, 3, 7, 8] {
            let n = p + 2;
            let mut u = vec![0.0; p + 1];
            u.push(0.5);
            u.extend(std::iter::repeat_n(1.0, p + 1));
            let mut pw = Vec::with_capacity(4 * n);
            let mut cpts = Vec::with_capacity(n);
            let mut euclid = [
                Vec::with_capacity(n),
                Vec::with_capacity(n),
                Vec::with_capacity(n),
            ];
            let mut a0 = [
                Vec::with_capacity(n),
                Vec::with_capacity(n),
                Vec::with_capacity(n),
            ];
            let mut w0 = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f64 / (n - 1) as f64;
                let w = 1.0 + 0.1 * (i % 3) as f64;
                let pt = [t, t * t, 0.25 * t];
                pw.extend_from_slice(&[pt[0] * w, pt[1] * w, pt[2] * w, w]);
                cpts.push(CPoint::new(pt[0] * w, pt[1] * w, pt[2] * w, w));
                for axis in 0..3 {
                    euclid[axis].push(pt[axis]);
                    a0[axis].push(pt[axis] * w);
                }
                w0.push(w);
            }
            // Control-point hull and rational hodograph hulls (1st and 2nd derivatives).
            let h0: [Ivl; 3] = core::array::from_fn(|axis| hull_slice(&euclid[axis]));
            let h0_about: [Ivl; 3] = core::array::from_fn(|axis| {
                Ivl::new(h0[axis].lo - about[axis], h0[axis].hi - about[axis])
            });
            let wh0 = hull_slice(&w0);
            let mut a1 = [Vec::new(), Vec::new(), Vec::new()];
            let mut w1 = Vec::new();
            for i in 0..(n - 1) {
                let denom = u[i + p + 1] - u[i + 1];
                let scale = p as f64 / denom;
                for axis in 0..3 {
                    a1[axis].push((a0[axis][i + 1] - a0[axis][i]) * scale);
                }
                w1.push((w0[i + 1] - w0[i]) * scale);
            }
            let ha1: [Ivl; 3] = core::array::from_fn(|axis| hull_slice(&a1[axis]));
            let wh1 = hull_slice(&w1);
            let h1: [Ivl; 3] = core::array::from_fn(|axis| (ha1[axis] - wh1 * h0[axis]) / wh0);
            let (ha2, wh2) = if p >= 2 {
                let mut a2 = [Vec::new(), Vec::new(), Vec::new()];
                let mut w2 = Vec::new();
                for i in 0..(n - 2) {
                    let denom = u[i + p + 1] - u[i + 2];
                    let scale = (p - 1) as f64 / denom;
                    for axis in 0..3 {
                        a2[axis].push((a1[axis][i + 1] - a1[axis][i]) * scale);
                    }
                    w2.push((w1[i + 1] - w1[i]) * scale);
                }
                (
                    core::array::from_fn(|axis| hull_slice(&a2[axis])),
                    hull_slice(&w2),
                )
            } else {
                ([Ivl::from(0.0); 3], Ivl::from(0.0))
            };
            let h2: [Ivl; 3] = core::array::from_fn(|axis| {
                (ha2[axis] - Ivl::from(2.0) * wh1 * h1[axis] - wh2 * h0[axis]) / wh0
            });

            let cn = NurbsCurve {
                p,
                n,
                u: u.clone(),
                pw,
            };
            let curve = BSplineCurve::from_nurb(NurbCurve::new(cpts, p, u).unwrap(), 3, true);
            let d_mid = curve_derivs_over(&cn, Ivl::new(0.2, 0.7), 2, None).unwrap();
            let d_about = curve_derivs_over_about(&cn, Ivl::new(0.2, 0.7), 2, None, about).unwrap();
            assert_eq!(d_mid.len(), 3);
            assert_eq!(d_about.len(), 3);
            let hulls_mid = [h0, h1, h2];
            let hulls_about = [h0_about, h1, h2];
            for (name, derivs, hulls) in [
                ("d_mid", &d_mid, &hulls_mid),
                ("d_about", &d_about, &hulls_about),
            ] {
                for (ord, (v, hull)) in derivs.iter().zip(hulls).enumerate() {
                    for (axis, ivl) in [v.x, v.y, v.z].into_iter().enumerate() {
                        assert!(
                            ivl.is_finite(),
                            "{name}[{ord}][{axis}] not finite for p={p}"
                        );
                        let width = ivl.hi - ivl.lo;
                        let hull_width = hull[axis].hi - hull[axis].lo;
                        assert!(
                            width <= hull_width,
                            "{name}[{ord}][{axis}] width {width} exceeds hull width {hull_width} \
                             for p={p}: {ivl:?} vs {:?}",
                            hull[axis]
                        );
                    }
                }
            }
            // Tightness (not soundness) check on the narrower interior subinterval `[0.35, 0.65]`
            // (still spanning interior knot 0.5): wider intervals such as `[0.2, 0.7]` can widen
            // past the global control-point/hodograph hull due to interval-arithmetic dependency,
            // whereas on `[0.35, 0.65]` positions stay within the (shifted) control-point hull
            // and derivatives stay within the rational hodograph hulls. Soundness is checked
            // separately below via exact `BSplineCurve::evaluate` containment across `[0.2, 0.7]`.
            let inner_mid = curve_derivs_over(&cn, Ivl::new(0.35, 0.65), 2, None).unwrap();
            let inner_about =
                curve_derivs_over_about(&cn, Ivl::new(0.35, 0.65), 2, None, about).unwrap();
            for (name, derivs, hulls) in [
                ("inner_mid", &inner_mid, &hulls_mid),
                ("inner_about", &inner_about, &hulls_about),
            ] {
                for (ord, (v, hull)) in derivs.iter().zip(hulls).enumerate() {
                    for (axis, ivl) in [v.x, v.y, v.z].into_iter().enumerate() {
                        assert!(
                            hull[axis].lo <= ivl.lo && ivl.hi <= hull[axis].hi,
                            "{name}[{ord}][{axis}] escaped hull for p={p}: {ivl:?} not in {:?}",
                            hull[axis]
                        );
                    }
                }
            }
            let mut saw_nonzero_pos = false;
            let mut saw_nonzero_d1 = false;
            let mut saw_nonzero_d2 = false;
            for &t in &samples {
                let sides: &[bool] = if t == 0.5 { &[true, false] } else { &[true] };
                for &from_left in sides {
                    let exact = curve.evaluate(t, 2, from_left, false).unwrap();
                    if exact[0].length() > 1e-3 {
                        saw_nonzero_pos = true;
                    }
                    if exact[1].length() > 1e-3 {
                        saw_nonzero_d1 = true;
                    }
                    if exact[2].length() > 1e-3 {
                        saw_nonzero_d2 = true;
                    }
                    for ord in 0..=2 {
                        let e = exact[ord];
                        let m = d_mid[ord];
                        assert!(
                            m.x.lo <= e.x && e.x <= m.x.hi,
                            "d_mid[{ord}].x missed {e:?} at p={p} t={t}: {m:?}"
                        );
                        assert!(
                            m.y.lo <= e.y && e.y <= m.y.hi,
                            "d_mid[{ord}].y missed {e:?} at p={p} t={t}: {m:?}"
                        );
                        assert!(
                            m.z.lo <= e.z && e.z <= m.z.hi,
                            "d_mid[{ord}].z missed {e:?} at p={p} t={t}: {m:?}"
                        );
                        let (ax, ay, az) = if ord == 0 {
                            (e.x - about[0], e.y - about[1], e.z - about[2])
                        } else {
                            (e.x, e.y, e.z)
                        };
                        let a = d_about[ord];
                        assert!(
                            a.x.lo <= ax && ax <= a.x.hi,
                            "d_about[{ord}].x missed ({ax},{ay},{az}) at p={p} t={t}: {a:?}"
                        );
                        assert!(
                            a.y.lo <= ay && ay <= a.y.hi,
                            "d_about[{ord}].y missed ({ax},{ay},{az}) at p={p} t={t}: {a:?}"
                        );
                        assert!(
                            a.z.lo <= az && az <= a.z.hi,
                            "d_about[{ord}].z missed ({ax},{ay},{az}) at p={p} t={t}: {a:?}"
                        );
                    }
                }
            }
            assert!(saw_nonzero_pos && saw_nonzero_d1, "p={p}");
            if p >= 2 {
                assert!(saw_nonzero_d2, "p={p}");
            }
        }
    }

    /// A curve's fields are public: a degree no scratch can hold is refused with the curve's
    /// other faults. Where no span covers the interval that is the answer, whatever the degree;
    /// where one does, the degree is refused, never a panic sizing its scratch.
    #[test]
    fn a_degree_past_the_scratch_is_refused_after_the_spans() {
        let no_span = NurbsCurve {
            p: usize::MAX - 1,
            n: 0,
            u: Vec::new(),
            pw: Vec::new(),
        };
        let err = curve_derivs_over(&no_span, Ivl::new(0.0, 1.0), 0, Some(0)).unwrap_err();
        assert!(
            err.to_string()
                .contains(SectionDegeneracy::NoSpanCoversInterval.what()),
            "{err}"
        );
        let spanned = NurbsCurve {
            p: usize::MAX,
            n: 0,
            u: vec![0.0, 1.0],
            pw: Vec::new(),
        };
        let err = curve_derivs_over(&spanned, Ivl::new(0.0, 1.0), 0, Some(0)).unwrap_err();
        assert!(err.to_string().contains("scratch"), "{err}");
        let order = NurbsCurve {
            p: 1,
            n: 2,
            u: vec![0.0, 0.0, 1.0, 1.0],
            pw: vec![0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 1.0],
        };
        // (`usize::MAX` orders have no count, one fewer has a count and no room)
        for ld in [usize::MAX, usize::MAX - 1] {
            let err = curve_derivs_over(&order, Ivl::new(0.0, 1.0), ld, None).unwrap_err();
            assert!(err.to_string().contains("scratch"), "{err}");
        }
    }
}
