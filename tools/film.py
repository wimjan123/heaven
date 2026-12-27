"""Generate assets/film.heav using the ACES 1.3 RRT + sRGB 100-nit dim ODT.

    uv run --no-project --with numpy python tools/film.py

Implements the Academy Color Encoding System (ACES 1.3) Blue Light Artifact Fix LMT,
Reference Rendering Transform (RRT), and sRGB 100-nit dim Output Device Transform (ODT)
from https://github.com/ampas/aces-dev (tag v1.3). Uses the same 3D LUT layout as tools/agx.py.

Copyright (c) 2015 Academy of Motion Picture Arts and Sciences (A.M.P.A.S.).
See NOTICE for the full ACES license terms and Disclaimer of Warranty.
"""

import json
from pathlib import Path
import struct

import numpy as np

SIDE, LOW, HIGH = 48, -10.0, 7.0
HALF_MIN = 5.96046448e-8
HALF_MAX = 65504.0

# SMPTE ST 2065-1 (AP0), ACEScg (AP1), and Rec. 709 / sRGB chromaticities: (Rx, Ry, Gx, Gy, Bx, By, Wx, Wy).
AP0 = (0.73470, 0.26530, 0.00000, 1.00000, 0.00010, -0.07700, 0.32168, 0.33767)
AP1 = (0.71300, 0.29300, 0.16500, 0.83000, 0.12800, 0.04400, 0.32168, 0.33767)
REC709 = (0.64000, 0.33000, 0.30000, 0.60000, 0.15000, 0.06000, 0.31270, 0.32900)

# Bradford cone response matrix (column-vector form, transposed from ACESlib.Utilities_Color.ctl).
BRADFORD = np.array(
    [
        [0.89510, 0.26640, -0.16140],
        [-0.75020, 1.71350, 0.03670],
        [0.03890, -0.06850, 1.02960],
    ],
    dtype=np.float64,
)

# LMT.Academy.BlueLightArtifactFix.ctl (column-vector form).
BLUE_LIGHT_FIX = np.array(
    [
        [0.9404372683, -0.0183068787, 0.0778696104],
        [0.0083786969, 0.8286599939, 0.1629613092],
        [0.0005471261, -0.0008833746, 1.0003362486],
    ],
    dtype=np.float64,
)

SPLINE_M = np.array([[0.5, -1.0, 0.5], [-1.0, 1.0, 0.5], [0.5, 0.0, 0.0]], dtype=np.float64)
CUBIC_M = np.array(
    [
        [-1.0 / 6, 3.0 / 6, -3.0 / 6, 1.0 / 6],
        [3.0 / 6, -6.0 / 6, 3.0 / 6, 0.0],
        [-3.0 / 6, 0.0, 3.0 / 6, 0.0],
        [1.0 / 6, 4.0 / 6, 1.0 / 6, 0.0],
    ],
    dtype=np.float64,
)


def rgb_to_xyz_matrix(pri):
    rx, ry, gx, gy, bx, by, wx, wy = pri
    m = np.array(
        [
            [rx / ry, gx / gy, bx / by],
            [1.0, 1.0, 1.0],
            [(1.0 - rx - ry) / ry, (1.0 - gx - gy) / gy, (1.0 - bx - by) / by],
        ],
        dtype=np.float64,
    )
    w = np.array([wx / wy, 1.0, (1.0 - wx - wy) / wy], dtype=np.float64)
    return m * np.linalg.solve(m, w)[None, :]


def bradford_cat(src_xy, dst_xy):
    src = np.array([src_xy[0] / src_xy[1], 1.0, (1.0 - src_xy[0] - src_xy[1]) / src_xy[1]])
    dst = np.array([dst_xy[0] / dst_xy[1], 1.0, (1.0 - dst_xy[0] - dst_xy[1]) / dst_xy[1]])
    scale = (BRADFORD @ dst) / (BRADFORD @ src)
    return np.linalg.inv(BRADFORD) @ np.diag(scale) @ BRADFORD


def sat_matrix(sat, luma):
    return (1.0 - sat) * np.tile(luma, (3, 1)) + np.eye(3) * sat


AP0_2_XYZ = rgb_to_xyz_matrix(AP0)
XYZ_2_AP0 = np.linalg.inv(AP0_2_XYZ)
AP1_2_XYZ = rgb_to_xyz_matrix(AP1)
XYZ_2_AP1 = np.linalg.inv(AP1_2_XYZ)
REC709_2_XYZ = rgb_to_xyz_matrix(REC709)
XYZ_2_REC709 = np.linalg.inv(REC709_2_XYZ)

D65_2_D60 = bradford_cat(REC709[6:8], AP0[6:8])
D60_2_D65 = bradford_cat(AP0[6:8], REC709[6:8])

REC709_2_AP0 = XYZ_2_AP0 @ D65_2_D60 @ REC709_2_XYZ
AP0_2_AP1 = XYZ_2_AP1 @ AP0_2_XYZ
AP1_2_AP0 = XYZ_2_AP0 @ AP1_2_XYZ
AP1_RGB2Y = AP1_2_XYZ[1]

RRT_SAT_MAT = sat_matrix(0.96, AP1_RGB2Y)
ODT_SAT_MAT = sat_matrix(0.93, AP1_RGB2Y)


def segmented_spline(x, coefs_low, coefs_high, min_pt, mid_pt, max_pt, slope_low, slope_high, n_knots):
    logx = np.log10(np.maximum(x, HALF_MIN))
    log_min_x, log_min_y = np.log10(min_pt[0]), np.log10(min_pt[1])
    log_mid_x = np.log10(mid_pt[0])
    log_max_x, log_max_y = np.log10(max_pt[0]), np.log10(max_pt[1])

    logy = np.empty_like(logx)
    below = logx <= log_min_x
    above = logx >= log_max_x
    low = (~below) & (logx < log_mid_x)
    high = (logx >= log_mid_x) & (~above)

    logy[below] = logx[below] * slope_low + (log_min_y - slope_low * log_min_x)
    logy[above] = logx[above] * slope_high + (log_max_y - slope_high * log_max_x)

    for mask, coefs, x0, x1 in ((low, coefs_low, log_min_x, log_mid_x), (high, coefs_high, log_mid_x, log_max_x)):
        if not np.any(mask):
            continue
        knot = (n_knots - 1) * (logx[mask] - x0) / (x1 - x0)
        j = np.clip(np.floor(knot).astype(np.intp), 0, n_knots - 2)
        t = knot - j
        cf = np.stack([coefs[j], coefs[j + 1], coefs[j + 2]], axis=-1)
        basis = cf @ SPLINE_M
        logy[mask] = basis[:, 0] * (t * t) + basis[:, 1] * t + basis[:, 2]

    return np.power(10.0, logy)


RRT_LOW = np.array([-4.0, -4.0, -3.1573765773, -0.4852499958, 1.8477324706, 1.8477324706])
RRT_HIGH = np.array([-0.7185482425, 2.0810307172, 3.6681241237, 4.0, 4.0, 4.0])
RRT_MIN = (0.18 * 2.0**-15, 0.0001)
RRT_MID = (0.18, 4.8)
RRT_MAX = (0.18 * 2.0**18, 10000.0)


def rrt_spline(x):
    return segmented_spline(x, RRT_LOW, RRT_HIGH, RRT_MIN, RRT_MID, RRT_MAX, 0.0, 0.0, 4)


ODT_LOW = np.array([-1.6989700043, -1.6989700043, -1.4779, -1.2291, -0.8648, -0.4480, 0.00518, 0.4511080334, 0.9113744414, 0.9113744414])
ODT_HIGH = np.array([0.5154386965, 0.8470437783, 1.1358, 1.3802, 1.5197, 1.5985, 1.6467, 1.6746091357, 1.6878733390, 1.6878733390])
ODT_MIN = (float(rrt_spline(np.array([0.18 * 2.0**-6.5]))[0]), 0.02)
ODT_MID = (float(rrt_spline(np.array([0.18]))[0]), 4.8)
ODT_MAX = (float(rrt_spline(np.array([0.18 * 2.0**6.5]))[0]), 48.0)


def odt_spline(x):
    return segmented_spline(x, ODT_LOW, ODT_HIGH, ODT_MIN, ODT_MID, ODT_MAX, 0.0, 0.04, 8)


def cubic_basis_shaper(x, width):
    y = np.zeros_like(x)
    inside = (x > -width / 2.0) & (x < width / 2.0)
    if np.any(inside):
        knot = (x[inside] + width / 2.0) * (4.0 / width)
        j = np.clip(np.floor(knot).astype(np.intp), 0, 3)
        t = knot - j
        monomials = np.stack([t**3, t**2, t, np.ones_like(t)], axis=-1)
        col = 3 - j
        y[inside] = np.sum(monomials * CUBIC_M[:, col].T, axis=-1) * 1.5
    return y


def dark_to_dim_surround(ap1):
    xyz = ap1 @ AP1_2_XYZ.T
    total = np.maximum(xyz.sum(axis=1), 1e-10)
    x = xyz[:, 0] / total
    y = xyz[:, 1] / total
    lum = np.power(np.maximum(xyz[:, 1], 0.0), 0.9811)
    safe_y = np.maximum(y, 1e-10)
    xyz_dim = np.stack([x * lum / safe_y, lum, (1.0 - x - y) * lum / safe_y], axis=-1)
    return xyz_dim @ XYZ_2_AP1.T


def srgb_encode(linear):
    gamma, offs = 2.4, 0.055
    yb = (offs * gamma / ((gamma - 1.0) * (1.0 + offs))) ** gamma
    rs = ((gamma - 1.0) / offs) ** (gamma - 1.0) * ((1.0 + offs) / gamma) ** gamma
    return np.where(linear >= yb, (1.0 + offs) * np.power(np.maximum(linear, 0.0), 1.0 / gamma) - offs, linear * rs)


def film(light):
    """Map linear sRGB light to display-encoded sRGB through ACES 1.3 RRT + sRGB ODT."""
    aces = light @ REC709_2_AP0.T
    aces = aces @ BLUE_LIGHT_FIX.T

    # RRT glow module.
    lo, hi = aces.min(axis=1), aces.max(axis=1)
    sat = (np.maximum(hi, 1e-10) - np.maximum(lo, 1e-10)) / np.maximum(hi, 1e-2)
    r, g, b = aces.T
    chroma = np.sqrt(np.maximum(b * (b - g) + g * (g - r) + r * (r - b), 0.0))
    yc = (r + g + b + 1.75 * chroma) / 3.0
    sx = (sat - 0.4) / 0.2
    s = 0.5 * (1.0 + np.sign(sx) * (1.0 - np.maximum(1.0 - np.abs(0.5 * sx), 0.0) ** 2))
    gain = 0.05 * s
    glow = np.where(yc <= (2.0 / 3.0) * 0.08, gain, np.where(yc >= 2.0 * 0.08, 0.0, gain * (0.08 / np.maximum(yc, 1e-10) - 0.5)))
    aces = aces * (1.0 + glow)[:, None]

    # RRT red modifier.
    r, g, b = aces.T
    hue = np.degrees(np.arctan2(np.sqrt(3.0) * (g - b), 2.0 * r - g - b))
    neutral = (r == g) & (g == b)
    hue = np.where(neutral, 180.0, hue)
    weight = cubic_basis_shaper(hue, 135.0)
    aces[:, 0] += weight * sat * (0.03 - aces[:, 0]) * (1.0 - 0.82)

    # RRT tonescale in AP1.
    rgb = np.clip(np.maximum(aces, 0.0) @ AP0_2_AP1.T, 0.0, HALF_MAX)
    rgb = rgb @ RRT_SAT_MAT.T
    oces_ap1 = rrt_spline(rgb)

    # ODT sRGB 100-nit dim.
    cinema_black = 10.0 ** np.log10(0.02)
    linear_cv = (odt_spline(oces_ap1) - cinema_black) / (48.0 - cinema_black)
    linear_cv = dark_to_dim_surround(linear_cv)
    linear_cv = linear_cv @ ODT_SAT_MAT.T
    xyz = linear_cv @ AP1_2_XYZ.T
    srgb_lin = np.clip((xyz @ D60_2_D65.T) @ XYZ_2_REC709.T, 0.0, 1.0)
    return srgb_encode(srgb_lin)


if __name__ == "__main__":
    steps = 0.18 * 2.0 ** np.linspace(LOW, HIGH, SIDE)
    steps[0] = 0.0
    blue, green, red = np.meshgrid(steps, steps, steps, indexing="ij")
    shown = film(np.stack([red, green, blue], -1).reshape(-1, 3))
    data = np.round(np.concatenate([shown, np.ones((len(shown), 1))], 1) * 65535).astype("<u2").tobytes()
    header = json.dumps({"kind": "look", "side": SIDE, "low": LOW, "high": HIGH, "blobs": {"texels": {"at": 0, "count": SIDE**3, "type": "u16x4"}}}).encode()
    out = Path(__file__).resolve().parents[1] / "assets/film.heav"
    out.write_bytes(b"HEAV" + struct.pack("<IQ", 1, len(header)) + header + bytes(-(16 + len(header)) % 64) + data)
    print(
        out,
        len(data),
        "grey becomes",
        film(np.array([[0.18] * 3])).round(3),
        "orange",
        film(np.array([[1.0, 0.35, 0.05]])).round(3),
        "white",
        film(np.array([[1.0] * 3])).round(3),
    )
