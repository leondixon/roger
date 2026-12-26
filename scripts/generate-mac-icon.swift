#!/usr/bin/env swift
import AppKit
import CoreGraphics
import Foundation
import QuartzCore

// Generates the macOS-styled squircle app icons (electron/icon-mac.png and build/icon.icns)
// from the square source icon (electron/icon.png), following the Apple macOS App Icon Grid
// (824x824 continuous superellipse centered in a 1024x1024 canvas with top-down drop shadow).
//
// Usage:
//   swift scripts/generate-mac-icon.swift [source-icon.png] [out-mac-png] [out-icns]

let args = CommandLine.arguments
let sourcePath = args.count > 1 ? args[1] : "electron/icon.png"
let outMacPngPath = args.count > 2 ? args[2] : "electron/icon-mac.png"
let outIcnsPath = args.count > 3 ? args[3] : "build/icon.icns"

guard let srcImage = NSImage(contentsOfFile: sourcePath),
      let srcCg = srcImage.cgImage(forProposedRect: nil, context: nil, hints: nil) else {
    fputs("Failed to load source icon at \(sourcePath)\n", stderr)
    exit(1)
}

/// Extracts the crisp pixel-art sprite from the source square icon and floods outer background
/// pixels to transparent while preserving dark interior pixels (e.g. the robot's visor).
func extractRobotSprite(from cg: CGImage) -> CGImage {
    let w = cg.width
    let h = cg.height
    let bytesPerRow = w * 4
    var pixels = [UInt8](repeating: 0, count: h * bytesPerRow)
    let cs = CGColorSpaceCreateDeviceRGB()
    guard let ctx = CGContext(
        data: &pixels,
        width: w,
        height: h,
        bitsPerComponent: 8,
        bytesPerRow: bytesPerRow,
        space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        fatalError("Failed to create pixel inspection context")
    }
    ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))

    let bgR = pixels[0]
    let bgG = pixels[1]
    let bgB = pixels[2]

    var minX = w, minY = h, maxX = -1, maxY = -1
    for y in 0..<h {
        for x in 0..<w {
            let idx = y * bytesPerRow + x * 4
            let r = pixels[idx], g = pixels[idx + 1], b = pixels[idx + 2], a = pixels[idx + 3]
            if a > 0 && (r != bgR || g != bgG || b != bgB) {
                if x < minX { minX = x }
                if y < minY { minY = y }
                if x > maxX { maxX = x }
                if y > maxY { maxY = y }
            }
        }
    }

    guard maxX >= minX, maxY >= minY,
          let cropped = cg.cropping(to: CGRect(x: minX, y: minY, width: maxX - minX + 1, height: maxY - minY + 1)) else {
        return cg
    }

    let cw = cropped.width
    let ch = cropped.height
    let cBytesPerRow = cw * 4
    var cPixels = [UInt8](repeating: 0, count: ch * cBytesPerRow)
    guard let cCtx = CGContext(
        data: &cPixels,
        width: cw,
        height: ch,
        bitsPerComponent: 8,
        bytesPerRow: cBytesPerRow,
        space: cs,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        return cropped
    }
    cCtx.draw(cropped, in: CGRect(x: 0, y: 0, width: cw, height: ch))

    func isBg(_ x: Int, _ y: Int) -> Bool {
        let i = y * cBytesPerRow + x * 4
        return cPixels[i] == bgR && cPixels[i + 1] == bgG && cPixels[i + 2] == bgB
    }

    var visited = [Bool](repeating: false, count: cw * ch)
    var queue: [(Int, Int)] = []
    queue.reserveCapacity(cw * ch / 2)

    for x in 0..<cw {
        if isBg(x, 0) { visited[x] = true; queue.append((x, 0)) }
        if isBg(x, ch - 1) { visited[(ch - 1) * cw + x] = true; queue.append((x, ch - 1)) }
    }
    for y in 0..<ch {
        if isBg(0, y) && !visited[y * cw] { visited[y * cw] = true; queue.append((0, y)) }
        if isBg(cw - 1, y) && !visited[y * cw + (cw - 1)] { visited[y * cw + (cw - 1)] = true; queue.append((cw - 1, y)) }
    }

    var head = 0
    let dirs = [(1, 0), (-1, 0), (0, 1), (0, -1)]
    while head < queue.count {
        let (cx, cy) = queue[head]
        head += 1
        let idx = cy * cBytesPerRow + cx * 4
        cPixels[idx] = 0
        cPixels[idx + 1] = 0
        cPixels[idx + 2] = 0
        cPixels[idx + 3] = 0
        for (dx, dy) in dirs {
            let nx = cx + dx, ny = cy + dy
            if nx >= 0, nx < cw, ny >= 0, ny < ch {
                let vIdx = ny * cw + nx
                if !visited[vIdx] && isBg(nx, ny) {
                    visited[vIdx] = true
                    queue.append((nx, ny))
                }
            }
        }
    }

    return cCtx.makeImage() ?? cropped
}

let robotSprite = extractRobotSprite(from: srcCg)

func renderMacIcon(size: Int) -> CGImage {
    let s = CGFloat(size)
    let scale = s / 1024.0

    // Apple macOS HIG App Icon Grid: 824x824 continuous squircle centered in 1024x1024
    let tileMargin = 100.0 * scale
    let tileSize = 824.0 * scale
    let cornerRadius = 185.4 * scale // 22.5% continuous superellipse curvature

    let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    guard let ctx = CGContext(
        data: nil,
        width: size,
        height: size,
        bitsPerComponent: 8,
        bytesPerRow: 0,
        space: colorSpace,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
    ) else {
        fatalError("Failed to create render context")
    }

    ctx.clear(CGRect(x: 0, y: 0, width: s, height: s))

    let rootLayer = CALayer()
    rootLayer.frame = CGRect(x: 0, y: 0, width: s, height: s)
    rootLayer.isGeometryFlipped = true

    // Soft downward macOS HIG drop shadow (in flipped Quartz rendering, negative height shifts shadow downward)
    let shadowLayer = CALayer()
    shadowLayer.frame = CGRect(x: tileMargin, y: tileMargin, width: tileSize, height: tileSize)
    shadowLayer.cornerRadius = cornerRadius
    shadowLayer.cornerCurve = .continuous
    shadowLayer.backgroundColor = CGColor(srgbRed: 0.082, green: 0.086, blue: 0.098, alpha: 1.0)
    shadowLayer.shadowColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1.0)
    shadowLayer.shadowOpacity = 0.34
    shadowLayer.shadowOffset = CGSize(width: 0, height: -12.0 * scale)
    shadowLayer.shadowRadius = 16.0 * scale
    rootLayer.addSublayer(shadowLayer)

    // Clipped continuous squircle tile
    let tileLayer = CALayer()
    tileLayer.frame = CGRect(x: tileMargin, y: tileMargin, width: tileSize, height: tileSize)
    tileLayer.cornerRadius = cornerRadius
    tileLayer.cornerCurve = .continuous
    tileLayer.masksToBounds = true

    // Rich dark graphite vertical gradient preserving Roger's #151619 obsidian palette
    let bgGradient = CAGradientLayer()
    bgGradient.frame = tileLayer.bounds
    bgGradient.colors = [
        CGColor(srgbRed: 0.145, green: 0.153, blue: 0.176, alpha: 1.0), // #25272D top sheen
        CGColor(srgbRed: 0.090, green: 0.094, blue: 0.110, alpha: 1.0), // #17181C mid
        CGColor(srgbRed: 0.063, green: 0.067, blue: 0.078, alpha: 1.0), // #101114 bottom depth
    ]
    bgGradient.locations = [0.0, 0.52, 1.0]
    bgGradient.startPoint = CGPoint(x: 0.5, y: 0.0)
    bgGradient.endPoint = CGPoint(x: 0.5, y: 1.0)
    tileLayer.addSublayer(bgGradient)

    // Subtle warm amber ambient glow behind Roger
    let glowLayer = CAGradientLayer()
    glowLayer.type = .radial
    glowLayer.frame = tileLayer.bounds
    glowLayer.colors = [
        CGColor(srgbRed: 0.831, green: 0.604, blue: 0.141, alpha: 0.13),
        CGColor(srgbRed: 0.831, green: 0.604, blue: 0.141, alpha: 0.04),
        CGColor(srgbRed: 0.831, green: 0.604, blue: 0.141, alpha: 0.0),
    ]
    glowLayer.locations = [0.0, 0.45, 1.0]
    glowLayer.startPoint = CGPoint(x: 0.5, y: 0.52)
    glowLayer.endPoint = CGPoint(x: 0.98, y: 0.98)
    tileLayer.addSublayer(glowLayer)

    let spriteMax = CGFloat(max(robotSprite.width, robotSprite.height))
    let spriteScale = (576.0 * scale) / spriteMax
    let robotW = round(CGFloat(robotSprite.width) * spriteScale)
    let robotH = round(CGFloat(robotSprite.height) * spriteScale)
    let robotX = round((tileSize - robotW) / 2.0)
    let robotY = round((tileSize - robotH) / 2.0)

    let robotLayer = CALayer()
    robotLayer.frame = CGRect(x: robotX, y: robotY, width: robotW, height: robotH)
    robotLayer.contents = robotSprite
    robotLayer.magnificationFilter = .nearest
    robotLayer.minificationFilter = size >= 128 ? .nearest : .trilinear
    robotLayer.shadowColor = CGColor(srgbRed: 0, green: 0, blue: 0, alpha: 1.0)
    robotLayer.shadowOpacity = 0.45
    robotLayer.shadowOffset = CGSize(width: 0, height: -10.0 * scale)
    robotLayer.shadowRadius = 14.0 * scale
    tileLayer.addSublayer(robotLayer)

    // Subtle top-lit specular inner rim so the dark squircle reads cleanly against dark Docks too
    let rimGradient = CAGradientLayer()
    rimGradient.frame = tileLayer.bounds
    rimGradient.colors = [
        CGColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.22),
        CGColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.08),
        CGColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 0.05),
    ]
    rimGradient.locations = [0.0, 0.45, 1.0]
    rimGradient.startPoint = CGPoint(x: 0.5, y: 0.0)
    rimGradient.endPoint = CGPoint(x: 0.5, y: 1.0)

    let rimStrokeWidth = max(1.0, 3.0 * scale)
    let rimMask = CALayer()
    rimMask.frame = tileLayer.bounds
    rimMask.cornerRadius = cornerRadius
    rimMask.cornerCurve = .continuous
    rimMask.borderWidth = rimStrokeWidth
    rimMask.borderColor = CGColor(srgbRed: 1.0, green: 1.0, blue: 1.0, alpha: 1.0)
    rimGradient.mask = rimMask
    tileLayer.addSublayer(rimGradient)

    rootLayer.addSublayer(tileLayer)

    ctx.saveGState()
    ctx.translateBy(x: 0, y: s)
    ctx.scaleBy(x: 1, y: -1)
    rootLayer.render(in: ctx)
    ctx.restoreGState()

    guard let outImage = ctx.makeImage() else {
        fatalError("Failed to create output image")
    }
    return outImage
}

func savePNG(_ image: CGImage, to path: String) {
    let url = URL(fileURLWithPath: path)
    let rep = NSBitmapImageRep(cgImage: image)
    guard let data = rep.representation(using: .png, properties: [:]) else {
        fatalError("Failed to encode PNG for \(path)")
    }
    do {
        try data.write(to: url)
    } catch {
        fatalError("Failed to write PNG to \(path): \(error)")
    }
}

// 1. Write 512x512 Mac Dock PNG (retina-sharp for Dock/Cmd+Tab while keeping repo file small)
let macMaster1024 = renderMacIcon(size: 1024)
let macDock512 = renderMacIcon(size: 512)
savePNG(macDock512, to: outMacPngPath)

// 2. Build complete macOS .iconset and compile .icns via iconutil
let tmpDir = FileManager.default.temporaryDirectory
    .appendingPathComponent("roger-icon-\(UUID().uuidString).iconset")
try FileManager.default.createDirectory(at: tmpDir, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: tmpDir) }

let iconsetSpecs: [(String, Int)] = [
    ("icon_16x16.png", 16),
    ("icon_16x16@2x.png", 32),
    ("icon_32x32.png", 32),
    ("icon_32x32@2x.png", 64),
    ("icon_128x128.png", 128),
    ("icon_128x128@2x.png", 256),
    ("icon_256x256.png", 256),
    ("icon_256x256@2x.png", 512),
    ("icon_512x512.png", 512),
    ("icon_512x512@2x.png", 1024),
]

for (filename, px) in iconsetSpecs {
    let img: CGImage
    if px == 1024 {
        img = macMaster1024
    } else if px == 512 {
        img = macDock512
    } else {
        img = renderMacIcon(size: px)
    }
    savePNG(img, to: tmpDir.appendingPathComponent(filename).path)
}

let proc = Process()
proc.executableURL = URL(fileURLWithPath: "/usr/bin/iconutil")
proc.arguments = ["-c", "icns", tmpDir.path, "-o", outIcnsPath]
try proc.run()
proc.waitUntilExit()
guard proc.terminationStatus == 0 else {
    fputs("iconutil failed with status \(proc.terminationStatus)\n", stderr)
    exit(proc.terminationStatus)
}

print("Generated \(outMacPngPath) and \(outIcnsPath)")
