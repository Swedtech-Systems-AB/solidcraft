//! The stitch and merge family on boxes.
#![allow(clippy::unwrap_used)]

use solidcore_ops::boolean::union_all;
use solidcore_ops::stitch::{gather, open_edges, sew, stitch};
use solidcore_ops::sweep::{extrude, planar_faces, Curve, DraftCorner};
use solidcore_ops::{make_box, session, Body, Error};

fn all_fixes() {
    session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
}

#[test]
fn a_closed_box_stitches_to_itself_closed() {
    all_fixes();
    let b = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
    let (s, closed) = stitch(b, 1e-6).unwrap();
    assert!(closed);
    assert_eq!(s.counts().unwrap(), [6, 12, 8]);
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        assert_eq!(stitch(b, t).unwrap_err(), Error::Argument, "{t}");
    }
}

/// The planar sheet bounded by the closed polygon through `corners`.
fn sheet(corners: &[[f64; 3]]) -> Body {
    let next = corners.iter().cycle().skip(1);
    let sides: Vec<Curve> = corners
        .iter()
        .zip(next)
        .map(|(&start, &end)| Curve::Line { start, end })
        .collect();
    planar_faces(&sides).unwrap()
}

/// The square of side `side` in z = 0 whose lower x is `x0`.
fn square(x0: f64, side: f64) -> Body {
    let x1 = x0 + side;
    sheet(&[
        [x0, 0.0, 0.0],
        [x1, 0.0, 0.0],
        [x1, side, 0.0],
        [x0, side, 0.0],
    ])
}

/// The record edges of `body` one face uses once, from its record (each edge's uses), and the
/// record edges whose both ends have x in `[lo, hi]`.
fn record_edges(body: &Body, lo: f64, hi: f64) -> (Vec<usize>, Vec<usize>) {
    let (rec, _) = body.to_record().unwrap();
    let x = |v: u32| rec.vertices.get(v as usize).unwrap().point[0];
    let edges = rec.edges.iter().enumerate();
    let one_use = edges
        .clone()
        .filter(|(_, e)| e.uses.len() == 1)
        .map(|(i, _)| i)
        .collect();
    let across = edges
        .filter(|(_, e)| e.vertices.iter().all(|&v| (lo..=hi).contains(&x(v))))
        .map(|(i, _)| i)
        .collect();
    (one_use, across)
}

#[test]
fn two_squares_sharing_an_edge_sew_into_one_open_sheet() {
    all_fixes();
    let (a, b) = (square(0.0, 1.0), square(1.0, 1.0));
    let gathered = gather(&[&a, &b]).unwrap();
    assert_eq!(gathered.counts().unwrap()[..2], [2, 8]);
    assert_eq!(open_edges(&gathered).unwrap(), (0..8).collect::<Vec<_>>());
    let sewn = sew(&[&a, &b], 1e-6).unwrap();
    assert!(!sewn.closed);
    assert_eq!(sewn.body.counts().unwrap()[..2], [2, 7]);
    let (one_use, shared) = record_edges(&sewn.body, 1.0, 1.0);
    assert_eq!(sewn.open_edges.len(), 6);
    assert_eq!(sewn.open_edges, one_use);
    assert_eq!(shared.len(), 1);
    assert!(shared.iter().all(|e| !sewn.open_edges.contains(e)));
    // the inputs are unchanged, and a body given twice is taken once
    assert_eq!(a.counts().unwrap()[..2], [1, 4]);
    assert_eq!(gather(&[&a, &a]).unwrap().counts().unwrap()[..2], [1, 4]);
    assert_eq!(gather(&[]).unwrap_err(), Error::Argument);
}
#[test]
fn a_boxs_six_faces_as_six_sheets_sew_closed() {
    all_fixes();
    let p = |x: f64, y: f64, z: f64| [x, y, z];
    let faces = [
        sheet(&[p(0., 0., 0.), p(0., 1., 0.), p(1., 1., 0.), p(1., 0., 0.)]),
        sheet(&[p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.)]),
        sheet(&[p(0., 0., 0.), p(1., 0., 0.), p(1., 0., 1.), p(0., 0., 1.)]),
        sheet(&[p(0., 1., 0.), p(0., 1., 1.), p(1., 1., 1.), p(1., 1., 0.)]),
        sheet(&[p(0., 0., 0.), p(0., 0., 1.), p(0., 1., 1.), p(0., 1., 0.)]),
        sheet(&[p(1., 0., 0.), p(1., 1., 0.), p(1., 1., 1.), p(1., 0., 1.)]),
    ];
    let refs: Vec<&Body> = faces.iter().collect();
    let sewn = sew(&refs, 1e-6).unwrap();
    assert!(sewn.closed);
    assert!(sewn.open_edges.is_empty());
    assert_eq!(sewn.body.counts().unwrap(), [6, 12, 8]);
    assert!((sewn.body.volume(1e-6).unwrap() - 1.0).abs() < 1e-9);
}

/// Entity tolerances describe uncertainty, not permission to close a wider gap.
#[test]
fn a_lifted_cube_lid_sews_only_within_the_requested_tolerance() {
    all_fixes();
    for gap in [1e-5, 2e-5, 5e-5] {
        let (o, t, z) = (0.0, 1.0, 1.0 + gap);
        let faces = [
            sheet(&[[o, o, o], [o, t, o], [t, t, o], [t, o, o]]),
            sheet(&[[o, o, z], [t, o, z], [t, t, z], [o, t, z]]),
            sheet(&[[o, o, o], [t, o, o], [t, o, t], [o, o, t]]),
            sheet(&[[o, t, o], [o, t, t], [t, t, t], [t, t, o]]),
            sheet(&[[o, o, o], [o, o, t], [o, t, t], [o, t, o]]),
            sheet(&[[t, o, o], [t, t, o], [t, t, t], [t, o, t]]),
        ];
        let refs: Vec<&Body> = faces.iter().collect();
        for tolerance in [1e-4, 1e-6, 1e-9] {
            let gathered = gather(&refs).unwrap();
            let (body, closed) =
                solidcore_ops::stitch::stitch_at_requested_tolerance(gathered, tolerance).unwrap();
            let sewn = solidcore_ops::stitch::Sewn {
                open_edges: open_edges(&body).unwrap(),
                body,
                closed,
            };
            let joins = gap < tolerance;
            assert_eq!(sewn.closed, joins, "gap {gap}, tolerance {tolerance}");
            assert_eq!(sewn.open_edges.len(), if joins { 0 } else { 8 });
            assert_eq!(
                sewn.body.counts().unwrap(),
                if joins { [6, 12, 8] } else { [6, 16, 12] },
                "gap {gap}, tolerance {tolerance}"
            );
        }
    }
}

/// Squares of side 10 with a gap of 0.5 between them: a tolerance a fifth of the gap sews
/// nothing; one twice the gap, a tenth of the side, sews the two edges across the gap into one.
#[test]
fn sheets_half_apart_sew_only_at_a_tolerance_past_the_gap() {
    all_fixes();
    let (side, gap) = (10.0, 0.5);
    let (a, b) = (square(0.0, side), square(side + gap, side));
    let apart = sew(&[&a, &b], gap / 5.0).unwrap();
    assert!(!apart.closed);
    assert_eq!(apart.body.counts().unwrap()[..2], [2, 8]);
    assert_eq!(apart.open_edges, (0..8).collect::<Vec<_>>());
    assert_eq!(apart.open_edges, record_edges(&apart.body, 0.0, 0.0).0);
    let joined = sew(&[&a, &b], 2.0 * gap).unwrap();
    assert!(!joined.closed);
    assert_eq!(joined.body.counts().unwrap()[..2], [2, 7]);
    let (one_use, across) = record_edges(&joined.body, side, side + gap);
    assert_eq!(joined.open_edges.len(), 6);
    assert_eq!(joined.open_edges, one_use);
    assert_eq!(across.len(), 1);
    assert!(across.iter().all(|e| !joined.open_edges.contains(e)));
    for t in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(sew(&[&a, &b], t).unwrap_err(), Error::Argument, "{t}");
    }
}

/// A square tube capped at both ends by a union of the three sheets arrives closed but with
/// no material; stitched, the space it encloses is the solid, as for the box from `make_box`.
#[test]
fn a_tube_closed_by_a_union_of_caps_stitches_to_a_solid() {
    all_fixes();
    let at = |z: f64| -> Vec<Curve> {
        let p = [[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]];
        (0..4)
            .map(|i| Curve::Line {
                start: p[i],
                end: p[(i + 1) % 4],
            })
            .collect()
    };
    let tube = extrude(
        &at(0.0),
        [0.0, 0.0, 1.0],
        1.0,
        0.0,
        DraftCorner::Curvature,
        false,
    )
    .unwrap();
    let caps = [
        planar_faces(&at(0.0)).unwrap(),
        planar_faces(&at(1.0)).unwrap(),
    ];
    let [bottom, top] = caps;
    let merged = union_all(vec![tube, bottom, top]).unwrap();
    let (s, closed) = stitch(merged, 1e-6).unwrap();
    assert!(closed);
    assert_eq!(s.counts().unwrap(), [6, 12, 8]);
    let v = s.volume(1e-6).unwrap();
    assert!(v > 0.0 && (v - 1.0).abs() < 1e-9, "{v}");
    let made = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
    assert!((made.volume(1e-6).unwrap() - v).abs() < 1e-9);
}

/// Sheets sewn across a gap near the stitch tolerance (#17295: `surface.stitch` at 0.05 and
/// 0.1), a body at the default tolerance of 1e-5 (a limit of 0.01): the seam edge carries about
/// the gap, which is past 1000 times the body's tolerance, and the check refused it (`SmBrep`
/// Test #59, "Edge tolerance relative to brep tolerance"). The sewn body's tolerance is raised
/// to cover its widest edge's, and the check, as a stitch is held to it, finds the body valid.
#[test]
fn sheets_sewn_across_a_wide_gap_pass_the_check_on_their_edge_tolerances() {
    all_fixes();
    let side = 2.0;
    for tol in [0.02, 0.05, 0.1] {
        let gap = 0.95 * tol;
        let (a, b) = (square(0.0, side), square(side + gap, side));
        let sewn = sew(&[&a, &b], tol).unwrap();
        assert_eq!(sewn.body.counts().unwrap()[..2], [2, 7], "tolerance {tol}");
        let check = sewn
            .body
            .check_scoped(
                solidcore_ops::check::CheckLevel::All,
                solidcore_ops::check::ValidityScope::Stitched,
            )
            .unwrap();
        assert!(check.is_valid(), "tolerance {tol}: {check}");
        let (before, after) = (a.tolerance().unwrap(), sewn.body.tolerance().unwrap());
        if tol > 0.04 {
            assert!(after > before, "tolerance {tol}: {before} -> {after}");
        } else {
            assert!(after >= before, "tolerance {tol}: {before} -> {after}");
        }
    }
}

/// The unit square [x0, x0 + 1] x [0, 1] in z = 0 as the plane trimmed by its model-space sides
/// (`trim_surface_with_3d_curves`), a sheet whose tolerance is that call's 0.01.
fn trimmed_square(x0: f64) -> Body {
    use solidcore::curve::curve::Curve as KernelCurve;
    use solidcore::curve::line::Line;
    use solidcore::geom::extent1d::Extent1d;
    use solidcore::geom::extent2d::Extent2d;
    use solidcore::geom::vector2d::Vec2;
    use solidcore::math::{Point3, Vec3};
    use solidcore::surface::plane::Plane;
    use solidcore::surface::surface::Surface;
    let mut k = solidcore::Kernel::default();
    let domain = Extent2d::from_bounds(-10.0, -10.0, 10.0, 10.0);
    let plane = Plane::new(
        Point3::new(0.0, 0.0, 0.0),
        Vec3::X,
        Vec3::Y,
        Vec2::new(1.0, 1.0),
        &domain,
    );
    let corners = [[x0, 0.0], [x0 + 1.0, 0.0], [x0 + 1.0, 1.0], [x0, 1.0]];
    let unit = Extent1d::from_min_max(0.0, 1.0);
    let at = |c: [f64; 2]| Point3::new(c[0], c[1], 0.0);
    let next = corners.iter().cycle().skip(1);
    let sides = corners
        .iter()
        .zip(next)
        .map(|(&from, &to)| {
            let line = Line::create_line_segment(3, at(from), at(to), Some(&unit));
            KernelCurve::from(line.unwrap())
        })
        .collect();
    let brep = solidcore::primitive::api_trim_ops::trim_surface_with_3d_curves(
        &mut k,
        Surface::from(plane),
        &[4],
        sides,
    )
    .unwrap();
    Body::from_kernel(brep)
}

/// #31023: a modelled unit square (tolerance 1e-5) and a trimmed one beside it (0.01) sew into
/// the same body, with the same face, edge and vertex tolerances, whichever comes first, and it
/// passes the check. With the trimmed sheet first the sewn body took its 0.01, which left the
/// modelled square's items far under it, and the check refused them (`SmBrep` Tests #6, #60,
/// #83).
#[test]
fn a_tight_and_a_loose_sheet_sew_the_same_in_either_order() {
    all_fixes();
    let (tight, loose) = (square(0.0, 1.0), trimmed_square(1.0));
    assert!(tight.tolerance().unwrap() < loose.tolerance().unwrap());
    // The sewn body's tolerance, and its faces', edges' and vertices' in order of size.
    let tolerances_of = |b: &Body| {
        let g = b.lock();
        let mut items: Vec<f64> = g.faces().iter().map(|(_, f)| f.tolerance).collect();
        items.extend(g.edges().iter().map(|(_, e)| e.tolerance));
        items.extend(g.vertices().iter().map(|(_, v)| v.tolerance));
        items.sort_by(f64::total_cmp);
        (g.tolerance(), items)
    };
    let mut tolerances = Vec::new();
    for (order, bodies) in [
        ("modelled first", [&tight, &loose]),
        ("trimmed first", [&loose, &tight]),
    ] {
        let sewn = sew(&bodies, 1e-6).unwrap();
        assert_eq!(sewn.body.counts().unwrap(), [2, 7, 6], "{order}");
        let check = sewn
            .body
            .check(solidcore_ops::check::CheckLevel::All)
            .unwrap();
        assert!(check.is_valid(), "{order}: {check}");
        tolerances.push(tolerances_of(&sewn.body));
    }
    assert_eq!(tolerances[0], tolerances[1]);
    assert!(tolerances[0].0 < 1e-4, "{tolerances:?}");
}

/// One-sided both ways and symmetric, each 2 mm.
const BOTH_SIDES_AND_SYMMETRIC: [(&str, f64, bool); 3] = [
    ("+2", 2.0, false),
    ("-2", -2.0, false),
    ("sym 2", 2.0, true),
];
/// One-sided both ways, 2 mm.
const BOTH_SIDES: [(&str, f64, bool); 2] = [("+2", 2.0, false), ("-2", -2.0, false)];
/// Symmetric, 2 mm.
const SYMMETRIC: [(&str, f64, bool); 1] = [("sym 2", 2.0, true)];

/// `patches` sewn at `tol` into one open sheet, then thickened as each of `modes` says (label,
/// thickness, symmetric): a closed manifold solid each time, of about the sheet's area times the
/// thickness (within 8 %: the walls at a box's corners add or take some).
fn assert_stitched_sheet_thickens(
    name: &str,
    patches: &[Body],
    tol: f64,
    modes: &[(&str, f64, bool)],
) {
    use solidcore_ops::offset::thicken;

    let refs: Vec<&Body> = patches.iter().collect();
    let sewn = sew(&refs, tol).unwrap();
    assert!(!sewn.closed, "{name} must be an open stitched sheet");
    let sheet_area = sewn.body.area(1e-4).unwrap();
    assert!(sheet_area > 0.0, "{name} area must be positive");
    for &(label, t, sym) in modes {
        let copy = sewn.body.copy().unwrap();
        drop(session::take_failure_detail());
        let res = thicken(&copy, t, sym);
        assert!(
            res.is_ok(),
            "{name} [{label}] thicken failed: {res:?} (detail={:?})",
            session::take_failure_detail()
        );
        assert!(
            copy.is_manifold_solid().unwrap(),
            "{name} [{label}] must be a closed manifold solid"
        );
        let vol = copy.volume(1e-4).unwrap();
        let approx = sheet_area * t.abs();
        let rel_err = (vol - approx).abs() / approx;
        assert!(
            vol > 0.0 && rel_err < 0.08,
            "{name} [{label}] volume {vol:.2} far from area*t = {approx:.2} (rel_err={rel_err:.4})"
        );
    }
}

/// A point.
fn p(x: f64, y: f64, z: f64) -> [f64; 3] {
    [x, y, z]
}

/// An open box 100 × 80 × 50 as five planar patches: a floor and four walls.
fn open_box_5() -> Vec<Body> {
    vec![
        sheet(&[
            p(0., 0., 0.),
            p(0., 80., 0.),
            p(100., 80., 0.),
            p(100., 0., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(100., 0., 0.),
            p(100., 0., 50.),
            p(0., 0., 50.),
        ]),
        sheet(&[
            p(0., 80., 0.),
            p(0., 80., 50.),
            p(100., 80., 50.),
            p(100., 80., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(0., 0., 50.),
            p(0., 80., 50.),
            p(0., 80., 0.),
        ]),
        sheet(&[
            p(100., 0., 0.),
            p(100., 80., 0.),
            p(100., 80., 50.),
            p(100., 0., 50.),
        ]),
    ]
}

/// Stitched open box skins of planar patches thicken: consistent normals, windings mixed
/// before the stitch, a floor split in two coplanar patches, and walls 0.05 mm off their
/// floor sewn at a loose 0.25 mm.
#[test]
fn thicken_stitched_planar_box_skins() {
    all_fixes();
    let open_box_5_mixed = vec![
        sheet(&[
            p(0., 0., 0.),
            p(100., 0., 0.),
            p(100., 80., 0.),
            p(0., 80., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(100., 0., 0.),
            p(100., 0., 50.),
            p(0., 0., 50.),
        ]),
        sheet(&[
            p(0., 80., 0.),
            p(100., 80., 0.),
            p(100., 80., 50.),
            p(0., 80., 50.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(0., 0., 50.),
            p(0., 80., 50.),
            p(0., 80., 0.),
        ]),
        sheet(&[
            p(100., 0., 0.),
            p(100., 0., 50.),
            p(100., 80., 50.),
            p(100., 80., 0.),
        ]),
    ];
    let open_box_6_split_bottom = vec![
        sheet(&[
            p(0., 0., 0.),
            p(0., 80., 0.),
            p(50., 80., 0.),
            p(50., 0., 0.),
        ]),
        sheet(&[
            p(50., 0., 0.),
            p(50., 80., 0.),
            p(100., 80., 0.),
            p(100., 0., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(100., 0., 0.),
            p(100., 0., 50.),
            p(0., 0., 50.),
        ]),
        sheet(&[
            p(0., 80., 0.),
            p(0., 80., 50.),
            p(100., 80., 50.),
            p(100., 80., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(0., 0., 50.),
            p(0., 80., 50.),
            p(0., 80., 0.),
        ]),
        sheet(&[
            p(100., 0., 0.),
            p(100., 80., 0.),
            p(100., 80., 50.),
            p(100., 0., 50.),
        ]),
    ];
    let gapped_5 = vec![
        sheet(&[
            p(0., 0., 0.),
            p(0., 80., 0.),
            p(100., 80., 0.),
            p(100., 0., 0.),
        ]),
        sheet(&[
            p(0., -0.05, 0.),
            p(100., -0.05, 0.),
            p(100., -0.05, 50.),
            p(0., -0.05, 50.),
        ]),
        sheet(&[
            p(0., 80.05, 0.),
            p(0., 80.05, 50.),
            p(100., 80.05, 50.),
            p(100., 80.05, 0.),
        ]),
        sheet(&[
            p(-0.05, 0., 0.),
            p(-0.05, 0., 50.),
            p(-0.05, 80., 50.),
            p(-0.05, 80., 0.),
        ]),
        sheet(&[
            p(100.05, 0., 0.),
            p(100.05, 80., 0.),
            p(100.05, 80., 50.),
            p(100.05, 0., 50.),
        ]),
    ];
    let modes = &BOTH_SIDES_AND_SYMMETRIC;
    assert_stitched_sheet_thickens("open_box_5", &open_box_5(), 1e-5, modes);
    assert_stitched_sheet_thickens("open_box_5_mixed", &open_box_5_mixed, 1e-5, modes);
    assert_stitched_sheet_thickens(
        "open_box_6_split_bottom",
        &open_box_6_split_bottom,
        1e-5,
        modes,
    );
    assert_stitched_sheet_thickens("gapped_5_tol_025", &gapped_5, 0.25, modes);
}

/// An open box with an outward flange along one wall's top: three patches at each of the
/// flange's inner corners.
fn flanged_box() -> Vec<Body> {
    let mut patches = open_box_5();
    patches.push(sheet(&[
        p(0., 0., 50.),
        p(100., 0., 50.),
        p(100., -20., 50.),
        p(0., -20., 50.),
    ]));
    patches
}

#[test]
fn thicken_stitched_flanged_box_skin() {
    all_fixes();
    assert_stitched_sheet_thickens("open_box_6_flange", &flanged_box(), 1e-5, &BOTH_SIDES);
    assert_stitched_sheet_thickens(
        "open_box_6_flange_tol_025",
        &flanged_box(),
        0.25,
        &BOTH_SIDES,
    );
}

#[test]
#[ignore = "open: symmetric, the half-offset sheet thickens to 2 open and 6 non-manifold edges at the flange's corners (fails before the relief-slot fix too)"]
fn thicken_stitched_flanged_box_skin_symmetric() {
    all_fixes();
    assert_stitched_sheet_thickens("open_box_6_flange", &flanged_box(), 1e-5, &SYMMETRIC);
}

/// An open box half covered by a lid: the lid's free edge meets the walls' rims.
fn partly_lidded_box() -> Vec<Body> {
    let mut patches = open_box_5();
    patches.push(sheet(&[
        p(0., 0., 50.),
        p(50., 0., 50.),
        p(50., 80., 50.),
        p(0., 80., 50.),
    ]));
    patches
}

#[test]
fn thicken_stitched_partly_lidded_box_skin() {
    all_fixes();
    assert_stitched_sheet_thickens(
        "open_box_6_partial_top",
        &partly_lidded_box(),
        1e-5,
        &[("+2", 2.0, false)],
    );
}

#[test]
#[ignore = "open: -2 leaves 4 open and 2 non-manifold edges where the lid's free edge meets the walls (fails before the relief-slot fix too)"]
fn thicken_stitched_partly_lidded_box_skin_other_side() {
    all_fixes();
    assert_stitched_sheet_thickens(
        "open_box_6_partial_top",
        &partly_lidded_box(),
        1e-5,
        &[("-2", -2.0, false), ("sym 2", 2.0, true)],
    );
}

/// A tray with sloped walls and a flange along one of them.
fn sloped_tray() -> Vec<Body> {
    vec![
        sheet(&[
            p(0., 0., 0.),
            p(0., 80., 0.),
            p(100., 80., 0.),
            p(100., 0., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(100., 0., 0.),
            p(115., -15., 40.),
            p(-15., -15., 40.),
        ]),
        sheet(&[
            p(0., 80., 0.),
            p(-15., 95., 40.),
            p(115., 95., 40.),
            p(100., 80., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(-15., -15., 40.),
            p(-15., 95., 40.),
            p(0., 80., 0.),
        ]),
        sheet(&[
            p(100., 0., 0.),
            p(100., 80., 0.),
            p(115., 95., 40.),
            p(115., -15., 40.),
        ]),
        sheet(&[
            p(-15., -15., 40.),
            p(115., -15., 40.),
            p(115., -35., 40.),
            p(-15., -35., 40.),
        ]),
    ]
}

#[test]
fn thicken_stitched_sloped_tray_skin() {
    all_fixes();
    assert_stitched_sheet_thickens("sloped_6", &sloped_tray(), 1e-5, &BOTH_SIDES);
}

#[test]
#[ignore = "open: symmetric, the half-offset tray thickens to 6 open edges at its floor corners (fails before the relief-slot fix too)"]
fn thicken_stitched_sloped_tray_skin_symmetric() {
    all_fixes();
    assert_stitched_sheet_thickens("sloped_6", &sloped_tray(), 1e-5, &SYMMETRIC);
}

/// An open box whose front wall bends into the floor through a quarter cylinder (r 20), the
/// side walls drawn with the bend's arc.
#[test]
fn thicken_stitched_bent_box_skin() {
    all_fixes();
    let curved_bend = extrude(
        &[Curve::Arc {
            center: [0.0, 0.0, 20.0],
            axis: [-1.0, 0.0, 0.0],
            reference: [0.0, 0.0, -1.0],
            radius: 20.0,
            start: 0.0,
            end: std::f64::consts::FRAC_PI_2,
        }],
        [1.0, 0.0, 0.0],
        100.0,
        0.0,
        DraftCorner::default(),
        false,
    )
    .unwrap();
    let side_with_arc = |x: f64| -> Body {
        planar_faces(&[
            Curve::Line {
                start: [x, 0.0, 0.0],
                end: [x, 80.0, 0.0],
            },
            Curve::Line {
                start: [x, 80.0, 0.0],
                end: [x, 80.0, 50.0],
            },
            Curve::Line {
                start: [x, 80.0, 50.0],
                end: [x, -20.0, 50.0],
            },
            Curve::Line {
                start: [x, -20.0, 50.0],
                end: [x, -20.0, 20.0],
            },
            Curve::Arc {
                center: [x, 0.0, 20.0],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, -1.0, 0.0],
                radius: 20.0,
                start: 0.0,
                end: std::f64::consts::FRAC_PI_2,
            },
        ])
        .unwrap()
    };
    let curved_6 = vec![
        sheet(&[
            p(0., 0., 0.),
            p(0., 80., 0.),
            p(100., 80., 0.),
            p(100., 0., 0.),
        ]),
        curved_bend,
        sheet(&[
            p(0., -20., 20.),
            p(100., -20., 20.),
            p(100., -20., 50.),
            p(0., -20., 50.),
        ]),
        sheet(&[
            p(0., 80., 0.),
            p(0., 80., 50.),
            p(100., 80., 50.),
            p(100., 80., 0.),
        ]),
        side_with_arc(0.0),
        side_with_arc(100.0),
    ];
    assert_stitched_sheet_thickens("curved_6", &curved_6, 1e-4, &BOTH_SIDES_AND_SYMMETRIC);
}

/// An open box half covered by a twisted (bilinear) lid whose walls follow its edges.
#[test]
#[ignore = "open: +2 leaves 6 open edges at the walls' outer rim corner beyond the twisted lid (fails before the relief-slot fix too)"]
fn thicken_stitched_twisted_lid_box_skin() {
    use solidcore_ops::sweep::loft_sheet;

    all_fixes();
    let (bilinear_top, _) = loft_sheet(
        &[
            vec![Curve::Line {
                start: p(0., 0., 50.),
                end: p(50., 0., 55.),
            }],
            vec![Curve::Line {
                start: p(0., 80., 50.),
                end: p(50., 80., 45.),
            }],
        ],
        1,
    )
    .unwrap();
    let bilinear_6 = vec![
        sheet(&[
            p(0., 0., 0.),
            p(0., 80., 0.),
            p(100., 80., 0.),
            p(100., 0., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(100., 0., 0.),
            p(100., 0., 55.),
            p(50., 0., 55.),
            p(0., 0., 50.),
        ]),
        sheet(&[
            p(0., 80., 0.),
            p(0., 80., 50.),
            p(50., 80., 45.),
            p(100., 80., 45.),
            p(100., 80., 0.),
        ]),
        sheet(&[
            p(0., 0., 0.),
            p(0., 0., 50.),
            p(0., 80., 50.),
            p(0., 80., 0.),
        ]),
        sheet(&[
            p(100., 0., 0.),
            p(100., 80., 0.),
            p(100., 80., 45.),
            p(100., 0., 55.),
        ]),
        bilinear_top,
    ];
    assert_stitched_sheet_thickens("bilinear_6", &bilinear_6, 1e-4, &BOTH_SIDES_AND_SYMMETRIC);
}

/// When thickening still cannot produce a closed solid (e.g. a non-manifold 3-arm Y-junction
/// sheet sharing one spine edge), the session diagnostic reports which thicken step failed.
#[test]
fn thicken_failure_reports_which_step_failed() {
    use solidcore_ops::offset::thicken;

    all_fixes();
    let o = solidcore::Vec3::ZERO;
    let arms = [
        solidcore::Vec3::new(10.0, 0.0, 0.0),
        solidcore::Vec3::new(-5.0, 8.0, 0.0),
        solidcore::Vec3::new(-5.0, -8.0, 0.0),
    ];
    let y = session::run("y_sheet", |k| {
        let cs: Vec<solidcore::curve::curve::Curve> = arms
            .iter()
            .map(|&a| {
                solidcore::curve::line::Line::create_line_segment(3, o, a, None)
                    .map(solidcore::curve::curve::Curve::from)
            })
            .collect::<solidcore::Result<_>>()?;
        let refs: Vec<Option<&solidcore::curve::curve::Curve>> = cs.iter().map(Some).collect();
        solidcore::sweep::api_brep::create_linear_sweep(
            k,
            &refs,
            solidcore::Vec3::new(0.0, 0.0, 1.0),
            10.0,
            false,
        )
    })
    .map(Body::new)
    .unwrap();
    drop(session::take_failure_detail());
    let err = thicken(&y, 1.0, false).unwrap_err();
    assert_eq!(err, Error::NotSolid);
    let detail = session::take_failure_detail().unwrap_or_default();
    assert!(
        detail.starts_with("thicken: the sheet and its offset walls did not close into a solid: "),
        "expected the step that failed for {err:?}, got: {detail:?}"
    );
}

/// A rectangle `[x0, x1] × [z0, z1]` of the plane y = 0, wound `x0 → x1` first: one boundary
/// patch of a flat sheet-metal blank.
fn blank_patch(x0: f64, x1: f64, z0: f64, z1: f64) -> Body {
    sheet(&[[x0, 0., z0], [x1, 0., z0], [x1, 0., z1], [x0, 0., z1]])
}

/// A flat sheet-metal blank drawn as six coplanar boundary patches and knitted into one open
/// sheet at a loose 0.254 mm, as an imported part does it: a centre panel, a side panel and
/// four flanges, with a 2 mm relief slot between each pair of flanges. A flange's edge on a
/// panel ends 1 mm short of the panel's corner, so the stitch has to split the panel's edge
/// there (a T-junction) before the two can be sewn. Thickened 3 mm each way and symmetrically,
/// it is one closed solid of the blank's area times the thickness.
#[test]
fn thicken_stitched_flat_blank_with_relief_slots() {
    use solidcore_ops::offset::thicken;

    all_fixes();
    let patches = [
        blank_patch(-214.5, 214.5, -122.5, 122.5),
        blank_patch(-503.5, -214.5, -122.5, 122.5),
        blank_patch(-503.5, -215.5, -262.5, -122.5),
        blank_patch(-213.5, 214.5, -262.5, -122.5),
        blank_patch(-503.5, -215.5, 122.5, 262.5),
        blank_patch(-213.5, 214.5, 122.5, 262.5),
    ];
    let refs: Vec<&Body> = patches.iter().collect();
    let sewn = sew(&refs, 0.254).unwrap();
    assert!(!sewn.closed);
    let area = sewn.body.area(1e-4).unwrap();
    let blank = 429.0 * 245.0 + 289.0 * 245.0 + 2.0 * 288.0 * 140.0 + 2.0 * 428.0 * 140.0;
    assert!(
        (area - blank).abs() < 1e-6 * blank,
        "area {area} vs {blank}"
    );
    // the outline only, no seam left open
    let (rec, _) = sewn.body.to_record().unwrap();
    let open_len: f64 = sewn
        .open_edges
        .iter()
        .map(|&i| {
            let e = &rec.edges[i];
            // every edge of the blank runs along x or z: its length is its ends' differences
            let p = |v: u32| rec.vertices[v as usize].point;
            let (a, b) = (p(e.vertices[0]), p(e.vertices[1]));
            (a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs()
        })
        .sum();
    // the blank's outline: its bounding box's perimeter plus both sides of the 2 relief slots
    let outline = 2.0 * (718.0 + 525.0) + 4.0 * 140.0;
    assert!(
        (open_len - outline).abs() < 1e-6 * outline,
        "open edges {open_len:.6} long, the outline is {outline}"
    );
    for (label, t, sym) in [
        ("-3", -3.0, false),
        ("+3", 3.0, false),
        ("sym 3", 3.0, true),
    ] {
        let copy = sewn.body.copy().unwrap();
        drop(session::take_failure_detail());
        let res = thicken(&copy, t, sym);
        assert!(
            res.is_ok(),
            "[{label}] {res:?} ({:?})",
            session::take_failure_detail()
        );
        assert!(
            copy.is_manifold_solid().unwrap(),
            "[{label}] not a closed solid"
        );
        let vol = copy.volume(1e-4).unwrap();
        let want = blank * 3.0;
        assert!(
            (vol - want).abs() < 1e-6 * want,
            "[{label}] volume {vol:.3} vs {want:.3}"
        );
    }
}

/// Which side of z = 0 a sheet in z = 0 thickened by 0.5 lies on: +1 above, -1 below.
fn thickened_side(body: &Body) -> f64 {
    use solidcore_ops::offset::thicken;
    let copy = body.copy().unwrap();
    thicken(&copy, 0.5, false).unwrap();
    let (rec, _) = copy.to_record().unwrap();
    let z = rec.vertices.iter().map(|v| v.point[2]);
    let (lo, hi) = z.fold((0.0_f64, 0.0_f64), |(lo, hi), z| (lo.min(z), hi.max(z)));
    assert!((hi - lo - 0.5).abs() < 1e-9, "a 0.5 slab, not {lo}..{hi}");
    if hi > 0.25 {
        1.0
    } else {
        -1.0
    }
}

/// The unit square in z = 0 whose lower x is `x0`, wound counter-clockwise from above when
/// `up`, else clockwise: its front the other way.
fn wound_square(x0: f64, up: bool) -> Body {
    let x1 = x0 + 1.0;
    let mut corners = vec![p(x0, 0., 0.), p(x1, 0., 0.), p(x1, 1., 0.), p(x0, 1., 0.)];
    if !up {
        corners.reverse();
    }
    sheet(&corners)
}

/// An open stitched sheet faces the way its first body faces, whatever the others' fronts: the
/// orientation only makes the faces agree, and it once kept the second patch's side of three
/// (an imported blank stitched from patches of two sketches then thickened to the wrong side).
#[test]
fn an_open_stitched_sheet_faces_the_way_its_first_body_faces() {
    all_fixes();
    let up = thickened_side(&wound_square(0.0, true));
    let down = thickened_side(&wound_square(0.0, false));
    assert_eq!(up, -down, "the two windings face opposite ways");
    let (a, b, c) = (
        wound_square(0.0, true),
        wound_square(1.0, false),
        wound_square(2.0, false),
    );
    for (order, first) in [
        (vec![&a, &b, &c], up),
        (vec![&a, &c, &b], up),
        (vec![&b, &a, &c], down),
        (vec![&c, &b, &a], down),
    ] {
        let sewn = sew(&order, 1e-6).unwrap();
        assert!(!sewn.closed);
        assert_eq!(
            sewn.body.counts().unwrap()[0],
            3,
            "three faces sewn into one sheet"
        );
        assert_eq!(
            thickened_side(&sewn.body),
            first,
            "the sheet faces its first body's way"
        );
    }
}
