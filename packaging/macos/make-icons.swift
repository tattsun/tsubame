// Draws the input modes' menu-bar icons: the mode's character, black on
// transparent, at 16 points and at twice that, as template images (macOS
// colours them for the menu bar). Run by build-bundle.sh:
//
//     make-icons <folder>
//
// writes hiragana.tiff, katakana.tiff, half-katakana.tiff,
// full-alphanumeric.tiff and direct.tiff into the folder.

import AppKit

guard CommandLine.arguments.count == 2 else {
    FileHandle.standardError.write("usage: make-icons <folder>\n".data(using: .utf8)!)
    exit(2)
}
let folder = URL(fileURLWithPath: CommandLine.arguments[1])
let icons = [
    ("hiragana", "あ"), ("katakana", "ア"), ("half-katakana", "ｱ"),
    ("full-alphanumeric", "Ａ"), ("direct", "A"),
]
let side: CGFloat = 16
for (name, glyph) in icons {
    let image = NSImage(size: NSSize(width: side, height: side))
    for scale in [1, 2] {
        let pixels = Int(side) * scale
        guard let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels,
            bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
            colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)
        else { exit(1) }
        rep.size = NSSize(width: side, height: side)
        NSGraphicsContext.saveGraphicsState()
        NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
        let attributes: [NSAttributedString.Key: Any] = [
            .font: NSFont.systemFont(ofSize: 13, weight: .medium),
            .foregroundColor: NSColor.black,
        ]
        let text = glyph as NSString
        let size = text.size(withAttributes: attributes)
        text.draw(
            at: NSPoint(x: (side - size.width) / 2, y: (side - size.height) / 2),
            withAttributes: attributes)
        NSGraphicsContext.restoreGraphicsState()
        image.addRepresentation(rep)
    }
    guard let tiff = image.tiffRepresentation else { exit(1) }
    try tiff.write(to: folder.appendingPathComponent("\(name).tiff"))
}
