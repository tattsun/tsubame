#!/usr/bin/env python3
"""Draws tsubame's Windows icon from the site's mark.

    make-icon.py              writes packaging/windows/icon/tsubame.ico
    make-icon.py --check      fails if the committed icon is not what this
                              script draws now, or holds anything but the
                              images
    make-icon.py --preview D  also writes into directory D each size as a
                              PNG, and sheet.png: every size on light and
                              dark backgrounds, as Windows shows them and
                              enlarged, to look at before committing

The mark is site/mark.svg, the swallow the owner chose for the site
(docs/site.md says where it comes from). The icon is the mark as the site
shows it in dark mode: the bird at 80 % on its pale rounded badge, because
an icon file has one picture for light and dark backgrounds alike, and the
navy bird alone disappears on a dark taskbar or Start menu. Eight sizes:
16, 20, 24, 32, 40 and 48 pixels (what Microsoft's requirements for input
methods ask for), 64, and 256 for Explorer's large views.

At 16, 20 and 24 pixels the whole drawing does not read: the white patch
on the front wing turns that wing into a pale smear, and the eye, the cheek
and the gradient are less than a pixel. Those sizes leave out the paths of
the colours in SMALL_LEAVES_OUT and draw the bird at 90 %: a navy swallow
with its wings in a V and a red throat.

The drawing is done here, by a small rasterizer that understands exactly
what mark.svg uses: filled paths of absolute M, L, C and Z commands, a
translation, one linear gradient, the badge's rounded rectangle. Anything
else in the file stops it, so that a changed mark is not drawn wrong in
silence. Coverage is the exact area of each pixel inside the outline
(nonzero rule), so small sizes come out as smooth as a browser draws them.
Only floating-point additions, multiplications, divisions and square roots
are used, which IEEE 754 defines exactly: every platform draws the same
pixels, and --check compares pixels (a PNG's compressed bytes may differ
between zlib versions; its image may not).

The file holds nothing but the images: the icon directory, the smaller
sizes as 32-bit bitmaps with alpha (what every Windows reads), 256 as a PNG
with only its header, image data and end chunks (no text, no time, no
colour profile).

Standard library only; no network. Run with `python3 -I -B`.
"""

import argparse
import math
import pathlib
import re
import struct
import sys
import xml.etree.ElementTree as ET
import zlib

ROOT = pathlib.Path(__file__).resolve().parent.parent
MARK = ROOT / "site" / "mark.svg"
ICON = ROOT / "packaging" / "windows" / "icon" / "tsubame.ico"

SIZES = (16, 20, 24, 32, 40, 48, 64, 256)
# Sizes stored as PNG (Windows Vista and later read PNG in an icon; smaller
# ones stay bitmaps, which every reader of icons understands).
PNG_SIZES = (256,)

# The badge, as mark.svg's dark-mode style draws it: the bird scaled by
# this much about the centre.
BIRD_SCALE = 0.8

# The small sizes: the bird larger on the badge, and without the details
# of these colours (the white of the wing, the cheek and the belly; the eye;
# a dark mark by the wing) and without the gradient. Each colour must be in the mark, so
# that a changed mark stops the script instead of keeping detail in silence.
SMALL_SIZES = (16, 20, 24)
SMALL_BIRD_SCALE = 0.9
SMALL_LEAVES_OUT = ("#f0edea", "#121312", "#233d61")

# Curves are cut into straight pieces no further than this from the curve,
# in pixels.
TOLERANCE = 0.02

SVG = "{http://www.w3.org/2000/svg}"

# A cubic Bezier's control distance for a quarter circle.
KAPPA = 0.5522847498307936


class MarkError(Exception):
    pass


# --- Reading the mark -------------------------------------------------------

NUMBER = r"[-+]?(?:\d+\.\d*|\.\d+|\d+)(?:[eE][-+]?\d+)?"
TOKEN = re.compile(r"\s*(?:([MLCZ])|(" + NUMBER + r"))\s*,?")


def parse_path(d):
    """The path's commands as ("M", p), ("L", p), ("C", p1, p2, p3), ("Z",)."""
    tokens = []
    pos = 0
    while pos < len(d):
        match = TOKEN.match(d, pos)
        if not match or match.end() == pos:
            raise MarkError(f"a path has something other than M, L, C, Z and numbers: {d[pos:pos + 20]!r}")
        tokens.append(match.group(1) or float(match.group(2)))
        pos = match.end()
    commands = []
    command = None
    i = 0
    while i < len(tokens):
        if isinstance(tokens[i], str):
            command = tokens[i]
            i += 1
            if command == "Z":
                commands.append(("Z",))
                continue
        elif command is None or command == "Z":
            raise MarkError("a path has numbers without a command")
        arity = {"M": 2, "L": 2, "C": 6}[command]
        values = tokens[i:i + arity]
        if len(values) < arity or any(isinstance(v, str) for v in values):
            raise MarkError(f"a path's {command} has too few numbers")
        points = [(values[j], values[j + 1]) for j in range(0, arity, 2)]
        if command == "C":
            commands.append(("C", *points))
        else:
            commands.append((command, points[0]))
            # Pairs after a moveto are linetos.
            if command == "M":
                command = "L"
        i += arity
    if not commands or commands[0][0] != "M":
        raise MarkError("a path does not start with M")
    return commands


def parse_colour(text):
    if not re.fullmatch(r"#[0-9a-fA-F]{6}", text):
        raise MarkError(f"not a colour of the form #rrggbb: {text!r}")
    return tuple(int(text[i:i + 2], 16) / 255 for i in (1, 3, 5))


def number(element, name):
    text = element.get(name)
    if text is None or not re.fullmatch(NUMBER, text):
        raise MarkError(f"<{element.tag.removeprefix(SVG)}> has no number {name}")
    return float(text)


def allow(element, names):
    extra = set(element.attrib) - set(names)
    if extra:
        raise MarkError(f"<{element.tag.removeprefix(SVG)}> has attributes this script does not draw: {sorted(extra)}")


def read_mark(path):
    """The badge and the bird's paths, in the bird's own coordinates.

    Returns (size, badge, offset, shapes): the square viewBox's side; the
    badge as (rx, colour); the bird's translation (dx, dy); and the shapes in
    painting order, each (paint, commands), paint a colour or a gradient
    ("gradient", (x1, y1, x2, y2), [(offset, colour), ...]).
    """
    root = ET.fromstring(path.read_text(encoding="utf-8"))
    if root.tag != SVG + "svg":
        raise MarkError("not an SVG file")
    allow(root, ["viewBox"])
    box = [float(v) for v in root.get("viewBox", "").split()]
    if len(box) != 4 or box[0] != 0 or box[1] != 0 or box[2] != box[3]:
        raise MarkError("the viewBox is not a square from 0 0")
    size = box[2]
    children = list(root)
    tags = [child.tag.removeprefix(SVG) for child in children]
    if tags != ["style", "rect", "g"]:
        raise MarkError(f"expected <style>, <rect class=badge>, <g class=bird>; found {tags}")
    style, rect, bird = children
    # The style shows the badge and scales the bird in dark mode; the icon
    # always draws that, with the numbers below.
    if style.text is None or "transform:scale(.8)" not in style.text or "transform-origin:801px 801px" not in style.text:
        raise MarkError("the dark-mode style is not the one this script draws (scale .8 about the centre)")
    if size / 2 != 801:
        raise MarkError("the badge's centre is not at 801 801")
    allow(rect, ["class", "width", "height", "rx", "fill"])
    if rect.get("class") != "badge" or number(rect, "width") != size or number(rect, "height") != size:
        raise MarkError("the badge is not a rectangle over the whole viewBox")
    badge = (number(rect, "rx"), parse_colour(rect.get("fill", "")))

    allow(bird, ["class"])
    if bird.get("class") != "bird" or len(bird) != 1:
        raise MarkError("expected one group inside <g class=bird>")
    group = bird[0]
    allow(group, ["transform"])
    move = re.fullmatch(r"translate\((" + NUMBER + r")[ ,]+(" + NUMBER + r")\)", group.get("transform", ""))
    if group.tag != SVG + "g" or not move:
        raise MarkError("the bird's group is not a translate()")
    offset = (float(move.group(1)), float(move.group(2)))

    gradients = {}
    shapes = []
    for element in group:
        tag = element.tag.removeprefix(SVG)
        if tag == "defs":
            allow(element, [])
            for gradient in element:
                if gradient.tag != SVG + "linearGradient":
                    raise MarkError(f"<defs> has <{gradient.tag.removeprefix(SVG)}>")
                allow(gradient, ["id", "gradientUnits", "x1", "y1", "x2", "y2"])
                if gradient.get("gradientUnits") != "userSpaceOnUse":
                    raise MarkError("a gradient is not in userSpaceOnUse")
                stops = []
                for stop in gradient:
                    if stop.tag != SVG + "stop":
                        raise MarkError("a gradient has something other than stops")
                    allow(stop, ["offset", "stop-color"])
                    stops.append((number(stop, "offset"), parse_colour(stop.get("stop-color", ""))))
                if len(stops) < 2 or [s[0] for s in stops] != sorted(s[0] for s in stops):
                    raise MarkError("a gradient's stops are not in order")
                line = tuple(number(gradient, name) for name in ("x1", "y1", "x2", "y2"))
                gradients[gradient.get("id")] = ("gradient", line, stops)
        elif tag == "path":
            allow(element, ["fill", "d"])
            fill = element.get("fill", "")
            reference = re.fullmatch(r"url\(#([\w-]+)\)", fill)
            if reference:
                if reference.group(1) not in gradients:
                    raise MarkError(f"a path refers to an unknown gradient {fill}")
                paint = gradients[reference.group(1)]
            else:
                paint = parse_colour(fill)
            shapes.append((paint, parse_path(element.get("d", ""))))
        else:
            raise MarkError(f"the bird has <{tag}>, which this script does not draw")
    if not shapes:
        raise MarkError("the bird has no paths")
    return size, badge, offset, shapes


def rounded_square(side, rx):
    """A rounded square from 0 0 as path commands (quarter circles as cubics)."""
    k = rx * KAPPA
    s = side
    return [
        ("M", (rx, 0.0)),
        ("L", (s - rx, 0.0)),
        ("C", (s - rx + k, 0.0), (s, rx - k), (s, rx)),
        ("L", (s, s - rx)),
        ("C", (s, s - rx + k), (s - rx + k, s), (s - rx, s)),
        ("L", (rx, s)),
        ("C", (rx - k, s), (0.0, s - rx + k), (0.0, s - rx)),
        ("L", (0.0, rx)),
        ("C", (0.0, rx - k), (rx - k, 0.0), (rx, 0.0)),
        ("Z",),
    ]


# --- Drawing ----------------------------------------------------------------

def flatten(commands, scale, dx, dy):
    """Closed polygons in pixels: X = scale * x + dx, Y = scale * y + dy."""
    polygons = []
    current = []
    start = None
    last = None

    def to_pixels(p):
        return (scale * p[0] + dx, scale * p[1] + dy)

    for command in commands:
        kind = command[0]
        if kind == "M":
            if len(current) > 1:
                polygons.append(current)
            last = start = to_pixels(command[1])
            current = [start]
        elif kind == "L":
            last = to_pixels(command[1])
            current.append(last)
        elif kind == "C":
            p0 = last
            p1, p2, p3 = (to_pixels(p) for p in command[1:])
            # Uniform pieces: the distance to the curve is at most
            # 3/4 * (largest second difference) / n^2.
            # (Products, not **, which goes through the C library's pow.)
            ax, ay = p0[0] - 2 * p1[0] + p2[0], p0[1] - 2 * p1[1] + p2[1]
            bx, by = p1[0] - 2 * p2[0] + p3[0], p1[1] - 2 * p2[1] + p3[1]
            second = max(math.sqrt(ax * ax + ay * ay), math.sqrt(bx * bx + by * by))
            pieces = max(1, math.ceil(math.sqrt(0.75 * second / TOLERANCE)))
            for i in range(1, pieces + 1):
                t = i / pieces
                u = 1 - t
                a, b, c, d = u * u * u, 3 * u * u * t, 3 * u * t * t, t * t * t
                current.append((a * p0[0] + b * p1[0] + c * p2[0] + d * p3[0],
                                a * p0[1] + b * p1[1] + c * p2[1] + d * p3[1]))
            last = p3
        elif kind == "Z":
            if start is not None:
                current.append(start)
                last = start
    if len(current) > 1:
        polygons.append(current)
    return polygons


def coverage(polygons, size):
    """Each pixel's covered area, 0 to 1 (nonzero rule), within the polygons' box.

    Returns (left, top, rows): rows[i][j] is the pixel left + j, top + i.
    Signed area is accumulated per pixel along each edge and summed along
    the row (the method of font-rs and stb_truetype's second rasterizer).
    """
    xs = [x for polygon in polygons for x, _ in polygon]
    ys = [y for polygon in polygons for _, y in polygon]
    left = min(size, max(0, math.floor(min(xs))))
    right = min(size, max(0, math.ceil(max(xs)) + 1))
    top = min(size, max(0, math.floor(min(ys))))
    bottom = min(size, max(0, math.ceil(max(ys))))
    rows = [[0.0] * (size + 2) for _ in range(bottom - top)]
    for polygon in polygons:
        for (x0, y0), (x1, y1) in zip(polygon, polygon[1:]):
            line(rows, top, size, x0, y0, x1, y1)
    result = []
    for row in rows:
        total = 0.0
        out = []
        for x in range(left, right):
            total += row[x]
            out.append(min(1.0, abs(total)))
        result.append(out)
    return left, top, result


def line(rows, top, size, x0, y0, x1, y1):
    if y0 == y1:
        return
    if y0 < y1:
        direction = 1.0
    else:
        direction = -1.0
        x0, y0, x1, y1 = x1, y1, x0, y0
    # Outside the canvas sideways: on its edge (the mark stays inside).
    x0 = min(max(x0, 0.0), float(size))
    x1 = min(max(x1, 0.0), float(size))
    slope = (x1 - x0) / (y1 - y0)
    x = x0
    first = max(0, math.floor(y0))
    if y0 < first:
        x += (first - y0) * slope
    for y in range(first, min(size, math.ceil(y1))):
        row = rows[y - top]
        dy = min(y + 1.0, y1) - max(float(y), y0)
        xnext = x + slope * dy
        d = dy * direction
        left, right = (x, xnext) if x < xnext else (xnext, x)
        left_floor = math.floor(left)
        right_ceil = math.ceil(right)
        if right_ceil <= left_floor + 1:
            # Within one pixel column.
            middle = 0.5 * (x + xnext) - left_floor
            row[left_floor] += d - d * middle
            row[left_floor + 1] += d * middle
        else:
            inverse = 1.0 / (right - left)
            left_frac = left - left_floor
            a0 = 0.5 * inverse * (1.0 - left_frac) * (1.0 - left_frac)
            right_frac = right - right_ceil + 1.0
            am = 0.5 * inverse * right_frac * right_frac
            row[left_floor] += d * a0
            if right_ceil == left_floor + 2:
                row[left_floor + 1] += d * (1.0 - a0 - am)
            else:
                a1 = inverse * (1.5 - left_frac)
                row[left_floor + 1] += d * (a1 - a0)
                for column in range(left_floor + 2, right_ceil - 1):
                    row[column] += d * inverse
                a2 = a1 + (right_ceil - left_floor - 3) * inverse
                row[right_ceil - 1] += d * (1.0 - a2 - am)
            row[right_ceil] += d * am
        x = xnext


def gradient_colour(paint, x, y):
    _, (x1, y1, x2, y2), stops = paint
    vx, vy = x2 - x1, y2 - y1
    t = ((x - x1) * vx + (y - y1) * vy) / (vx * vx + vy * vy)
    t = min(max(t, stops[0][0]), stops[-1][0])
    for (o0, c0), (o1, c1) in zip(stops, stops[1:]):
        if t <= o1:
            f = 0.0 if o1 == o0 else (t - o0) / (o1 - o0)
            return tuple(a + (b - a) * f for a, b in zip(c0, c1))
    return stops[-1][1]


def draw(mark, size):
    """The icon at `size` pixels: rows of (r, g, b, a), 0 to 255, not premultiplied."""
    side, (rx, badge_colour), (ox, oy), shapes = mark
    bird_scale = BIRD_SCALE
    if size in SMALL_SIZES:
        bird_scale = SMALL_BIRD_SCALE
        left_out = [parse_colour(colour) for colour in SMALL_LEAVES_OUT]
        for colour, text in zip(left_out, SMALL_LEAVES_OUT):
            if not any(paint == colour for paint, _ in shapes):
                raise MarkError(f"the mark has no path of {text}, which the small sizes leave out")
        shapes = [(paint, commands) for paint, commands in shapes
                  if paint[0] != "gradient" and paint not in left_out]
    # Premultiplied red, green, blue, alpha, 0 to 1.
    pixels = [[[0.0, 0.0, 0.0, 0.0] for _ in range(size)] for _ in range(size)]

    def paint(polygons, fill, to_user):
        left, top, cover = coverage(polygons, size)
        for y, row in enumerate(cover, top):
            out = pixels[y]
            for x, alpha in enumerate(row, left):
                if alpha <= 0.0:
                    continue
                if fill[0] == "gradient":
                    colour = gradient_colour(fill, *to_user(x + 0.5, y + 0.5))
                else:
                    colour = fill
                pixel = out[x]
                keep = 1.0 - alpha
                pixel[0] = colour[0] * alpha + pixel[0] * keep
                pixel[1] = colour[1] * alpha + pixel[1] * keep
                pixel[2] = colour[2] * alpha + pixel[2] * keep
                pixel[3] = alpha + pixel[3] * keep

    unit = size / side
    paint(flatten(rounded_square(side, rx), unit, 0.0, 0.0), badge_colour, None)
    # The bird: translated, then scaled about the centre, then to pixels.
    centre = side / 2
    scale = bird_scale * unit
    dx = ((ox - centre) * bird_scale + centre) * unit
    dy = ((oy - centre) * bird_scale + centre) * unit

    def to_user(px, py):
        return ((px - dx) / scale, (py - dy) / scale)

    for fill, commands in shapes:
        paint(flatten(commands, scale, dx, dy), fill, to_user)

    image = []
    for row in pixels:
        out = []
        for r, g, b, a in row:
            alpha = to_byte(a)
            if alpha == 0:
                out.append((0, 0, 0, 0))
            else:
                out.append((to_byte(r / a), to_byte(g / a), to_byte(b / a), alpha))
        image.append(out)
    return image


def to_byte(value):
    return min(255, max(0, int(value * 255 + 0.5)))


# --- Writing and reading the files ------------------------------------------

def png(image):
    """A PNG with nothing but IHDR, IDAT and IEND."""
    height = len(image)
    width = len(image[0])
    raw = bytearray()
    previous = bytes(width * 4)
    for row in image:
        line_bytes = bytes(v for pixel in row for v in pixel)
        best = None
        for kind in range(5):
            filtered = filter_row(kind, line_bytes, previous)
            cost = sum(v if v < 128 else 256 - v for v in filtered)
            if best is None or cost < best[0]:
                best = (cost, kind, filtered)
        raw.append(best[1])
        raw += best[2]
        previous = line_bytes

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(bytes(raw), 9)) + chunk(b"IEND", b""))


def paeth(a, b, c):
    p = a + b - c
    pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
    if pa <= pb and pa <= pc:
        return a
    return b if pb <= pc else c


def filter_row(kind, row, previous):
    out = bytearray(len(row))
    for i, value in enumerate(row):
        a = row[i - 4] if i >= 4 else 0
        b = previous[i]
        c = previous[i - 4] if i >= 4 else 0
        predictor = (0, a, b, (a + b) // 2, paeth(a, b, c))[kind]
        out[i] = (value - predictor) & 0xFF
    return bytes(out)


def unfilter_png(data):
    """The image of a PNG this script writes (8-bit RGBA, not interlaced)."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise MarkError("an image is not a PNG")
    pos = 8
    chunks = []
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos:pos + 4])
        kind = data[pos + 4:pos + 8]
        body = data[pos + 8:pos + 8 + length]
        (crc,) = struct.unpack(">I", data[pos + 8 + length:pos + 12 + length])
        if zlib.crc32(kind + body) != crc:
            raise MarkError("a PNG chunk's checksum is wrong")
        chunks.append((kind, body))
        pos += 12 + length
    kinds = [kind for kind, _ in chunks]
    if kinds != [b"IHDR", b"IDAT", b"IEND"]:
        raise MarkError(f"the PNG has chunks other than IHDR, one IDAT and IEND: {kinds}")
    width, height, depth, colour, method, filtering, interlace = struct.unpack(">IIBBBBB", chunks[0][1])
    if (depth, colour, method, filtering, interlace) != (8, 6, 0, 0, 0):
        raise MarkError("the PNG is not 8-bit RGBA without interlacing")
    raw = zlib.decompress(chunks[1][1])
    stride = width * 4
    image = []
    previous = bytearray(stride)
    pos = 0
    for _ in range(height):
        kind = raw[pos]
        line_bytes = bytearray(raw[pos + 1:pos + 1 + stride])
        pos += 1 + stride
        for i in range(stride):
            a = line_bytes[i - 4] if i >= 4 else 0
            b = previous[i]
            c = previous[i - 4] if i >= 4 else 0
            predictor = (0, a, b, (a + b) // 2, paeth(a, b, c))[kind]
            line_bytes[i] = (line_bytes[i] + predictor) & 0xFF
        image.append([tuple(line_bytes[i:i + 4]) for i in range(0, stride, 4)])
        previous = line_bytes
    if pos != len(raw):
        raise MarkError("the PNG has data after its image")
    return width, height, image


def bitmap(image):
    """An icon image as a 32-bit bitmap: header, colours bottom-up, mask."""
    size = len(image)
    mask_stride = ((size + 31) // 32) * 4
    colours = bytearray()
    mask = bytearray()
    for row in reversed(image):
        bits = bytearray(mask_stride)
        for x, (r, g, b, a) in enumerate(row):
            colours += bytes((b, g, r, a))
            if a == 0:
                bits[x // 8] |= 0x80 >> (x % 8)
        mask += bits
    header = struct.pack("<IiiHHIIiiII", 40, size, size * 2, 1, 32, 0, len(colours) + len(mask), 0, 0, 0, 0)
    return header + bytes(colours) + bytes(mask)


def icon_file(images):
    """The .ico: its directory, then each image, smallest first."""
    entries = []
    blobs = []
    offset = 6 + 16 * len(images)
    for size, image in images:
        blob = png(image) if size in PNG_SIZES else bitmap(image)
        side = 0 if size == 256 else size
        entries.append(struct.pack("<BBBBHHII", side, side, 0, 0, 1, 32, len(blob), offset))
        blobs.append(blob)
        offset += len(blob)
    return struct.pack("<HHH", 0, 1, len(images)) + b"".join(entries) + b"".join(blobs)


def read_icon(data):
    """[(size, image)] of an .ico this script writes; anything else is an error."""
    reserved, kind, count = struct.unpack("<HHH", data[:6])
    if reserved != 0 or kind != 1:
        raise MarkError("not an icon file")
    images = []
    end = 6 + 16 * count
    for i in range(count):
        width, height, colours, reserved, planes, bits, length, offset = struct.unpack(
            "<BBBBHHII", data[6 + 16 * i:22 + 16 * i])
        size = width or 256
        if height != width or colours or reserved or planes != 1 or bits != 32:
            raise MarkError(f"entry {i} is not a square 32-bit image")
        if offset != end:
            raise MarkError(f"entry {i} does not follow the one before it")
        blob = data[offset:offset + length]
        end = offset + length
        if size in PNG_SIZES:
            png_width, png_height, image = unfilter_png(blob)
            if (png_width, png_height) != (size, size):
                raise MarkError(f"the {size}-pixel PNG is {png_width} x {png_height}")
        else:
            header = struct.unpack("<IiiHHIIiiII", blob[:40])
            if header != (40, size, size * 2, 1, 32, 0, len(blob) - 40, 0, 0, 0, 0):
                raise MarkError(f"the {size}-pixel bitmap's header is not this script's")
            stride = size * 4
            rows = [blob[40 + y * stride:40 + (y + 1) * stride] for y in range(size)]
            image = [[(row[x + 2], row[x + 1], row[x], row[x + 3]) for x in range(0, stride, 4)]
                     for row in reversed(rows)]
            if bitmap(image) != blob:
                raise MarkError(f"the {size}-pixel bitmap's mask does not match its colours")
        images.append((size, image))
    if end != len(data):
        raise MarkError("the icon file has bytes after its images")
    return images


# --- Looking at it ----------------------------------------------------------

BACKGROUNDS = ((255, 255, 255), (243, 243, 243), (32, 32, 32), (28, 28, 28))


def sheet(images):
    """Every size on each background: as shown, then enlarged 4 times."""
    margin = 8
    zoom = 4
    big = max(size for size, _ in images if size < 256)
    column = big + margin + big * zoom + margin
    width = margin + column * len(BACKGROUNDS)
    height = margin + sum(size * zoom + margin for size, _ in images if size < 256) + 256 + margin
    canvas = [[(128, 128, 128, 255)] * width for _ in range(height)]

    def put(x0, y0, image, background, factor):
        for y, row in enumerate(image):
            for x, (r, g, b, a) in enumerate(row):
                colour = tuple((c * a + k * (255 - a) + 127) // 255 for c, k in zip((r, g, b), background))
                for yy in range(factor):
                    line_ = canvas[y0 + y * factor + yy]
                    for xx in range(factor):
                        line_[x0 + x * factor + xx] = colour + (255,)

    for index, background in enumerate(BACKGROUNDS):
        x0 = margin + index * column
        for y in range(height):
            for x in range(x0 - margin // 2, x0 + column - margin // 2):
                canvas[y][x] = background + (255,)
        y0 = margin
        for size, image in images:
            if size == 256:
                put(x0, y0, image, background, 1)
                y0 += 256 + margin
            else:
                put(x0, y0, image, background, 1)
                put(x0 + big + margin, y0, image, background, zoom)
                y0 += size * zoom + margin
    return canvas


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--check", action="store_true", help="compare with the committed icon instead of writing it")
    parser.add_argument("--preview", type=pathlib.Path, help="also write PNGs of each size and a sheet here")
    args = parser.parse_args()
    try:
        mark = read_mark(MARK)
        images = [(size, draw(mark, size)) for size in SIZES]
        if args.preview:
            args.preview.mkdir(parents=True, exist_ok=True)
            for size, image in images:
                (args.preview / f"{size}.png").write_bytes(png(image))
            (args.preview / "sheet.png").write_bytes(png(sheet(images)))
        if args.check:
            committed = read_icon(ICON.read_bytes())
            if [size for size, _ in committed] != list(SIZES):
                raise MarkError(f"the committed icon has the sizes {[size for size, _ in committed]}, not {list(SIZES)}")
            for (size, image), (_, theirs) in zip(images, committed):
                if image != theirs:
                    differ = sum(a != b for row, other in zip(image, theirs) for a, b in zip(row, other))
                    raise MarkError(f"the committed icon's {size}-pixel image differs in {differ} pixels "
                                    "from what this script draws: run scripts/make-icon.py and commit the result")
            print(f"{ICON.relative_to(ROOT)}: the mark drawn at {', '.join(map(str, SIZES))} pixels, nothing else")
        else:
            data = icon_file(images)
            # Read back: the file is what --check accepts.
            if [image for _, image in read_icon(data)] != [image for _, image in images]:
                raise MarkError("the icon file does not read back as drawn")
            ICON.parent.mkdir(parents=True, exist_ok=True)
            ICON.write_bytes(data)
            print(f"wrote {ICON.relative_to(ROOT)} ({len(data)} bytes)")
    except MarkError as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
