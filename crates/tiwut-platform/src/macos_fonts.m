#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreText/CoreText.h>
#import <Foundation/Foundation.h>
#include <math.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    uint32_t font_handle;
    uint16_t glyph_id;
    uint16_t _pad;
    float x;
    float y;
    float advance;
    uint32_t utf8_byte_offset;
} TiwutShapedGlyph;

typedef struct {
    uint32_t width;
    uint32_t height;
    int32_t bearing_x;
    int32_t bearing_y;
    uint8_t is_color;
    uint8_t _pad[3];
    uint8_t *pixels;
    size_t pixels_len;
} TiwutGlyphBitmap;

typedef struct {
    float ascent;
    float descent;
    float leading;
    float line_height;
} TiwutFontMetrics;

#define MAX_FONT_SLOTS 2048
static CTFontRef g_fonts[MAX_FONT_SLOTS];
static uint32_t g_font_count = 0;

static uint32_t intern_ctfont(CTFontRef font) {
    if (!font) return 0;
    for (uint32_t i = 0; i < g_font_count; i++) {
        if (g_fonts[i] == font || CFEqual(g_fonts[i], font)) {
            return i + 1;
        }
    }
    if (g_font_count < MAX_FONT_SLOTS) {
        CFRetain(font);
        g_fonts[g_font_count] = font;
        g_font_count++;
        return g_font_count;
    }
    return 1;
}

static CTFontRef get_ctfont(uint32_t handle) {
    if (handle == 0 || handle > g_font_count) return NULL;
    return g_fonts[handle - 1];
}

static NSFontWeight map_ns_weight(int weight) {
    if (weight <= 250) return NSFontWeightUltraLight;
    if (weight <= 350) return NSFontWeightLight;
    if (weight <= 450) return NSFontWeightRegular;
    if (weight <= 550) return NSFontWeightMedium;
    if (weight <= 650) return NSFontWeightSemibold;
    if (weight <= 750) return NSFontWeightBold;
    if (weight <= 850) return NSFontWeightHeavy;
    return NSFontWeightBlack;
}

uint32_t tiwut_font_create(const char *family, float size_px, int weight, int italic) {
    @autoreleasepool {
        if (size_px < 1.0f) size_px = 1.0f;
        NSString *fam = family ? [NSString stringWithUTF8String:family] : @"system-ui";
        NSString *lower = [[fam lowercaseString] stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]];
        NSFont *ns_font = nil;
        NSFontWeight w = map_ns_weight(weight);

        if (lower.length == 0 ||
            [lower isEqualToString:@"system-ui"] ||
            [lower isEqualToString:@"-apple-system"] ||
            [lower isEqualToString:@"sans-serif"] ||
            [lower isEqualToString:@"cantarell"] ||
            [lower isEqualToString:@"adwaita sans"] ||
            [lower isEqualToString:@"inter"] ||
            [lower isEqualToString:@"segoe ui"]) {
            ns_font = [NSFont systemFontOfSize:size_px weight:w];
        } else if ([lower isEqualToString:@"monospace"] ||
                   [lower isEqualToString:@"ui-monospace"] ||
                   [lower isEqualToString:@"adwaita mono"] ||
                   [lower isEqualToString:@"sf mono"] ||
                   [lower isEqualToString:@"menlo"] ||
                   [lower isEqualToString:@"consolas"]) {
            ns_font = [NSFont monospacedSystemFontOfSize:size_px weight:w];
        } else if ([lower isEqualToString:@"serif"] || [lower isEqualToString:@"times"]) {
            ns_font = [NSFont fontWithName:@"Georgia" size:size_px];
            if (!ns_font) ns_font = [NSFont fontWithName:@"Times New Roman" size:size_px];
        } else {
            ns_font = [NSFont fontWithName:fam size:size_px];
        }

        if (!ns_font) {
            ns_font = [NSFont systemFontOfSize:size_px weight:w];
        }

        if (italic) {
            NSFontManager *fm = [NSFontManager sharedFontManager];
            NSFont *it = [fm convertFont:ns_font toHaveTrait:NSItalicFontMask];
            if (it) ns_font = it;
        }
        if (weight >= 600 && !([lower isEqualToString:@"system-ui"] || [lower isEqualToString:@"-apple-system"] || [lower isEqualToString:@"sans-serif"] || [lower isEqualToString:@"monospace"])) {
            NSFontManager *fm = [NSFontManager sharedFontManager];
            NSFont *bd = [fm convertFont:ns_font toHaveTrait:NSBoldFontMask];
            if (bd) ns_font = bd;
        }

        CTFontRef ct = (__bridge CTFontRef)ns_font;
        return intern_ctfont(ct);
    }
}

void tiwut_font_metrics(uint32_t font_handle, TiwutFontMetrics *out) {
    if (!out) return;
    CTFontRef ct = get_ctfont(font_handle);
    if (!ct) {
        out->ascent = 12.0f;
        out->descent = 3.0f;
        out->leading = 2.0f;
        out->line_height = 17.0f;
        return;
    }
    CGFloat asc = CTFontGetAscent(ct);
    CGFloat desc = CTFontGetDescent(ct);
    CGFloat lead = CTFontGetLeading(ct);
    out->ascent = (float)asc;
    out->descent = (float)desc;
    out->leading = (float)lead;
    out->line_height = (float)ceil(asc + desc + fmax(lead, 2.0));
}

size_t tiwut_shape_text(
    uint32_t font_handle,
    const uint8_t *utf8,
    size_t len,
    TiwutShapedGlyph *out_glyphs,
    size_t cap,
    float *out_total_advance
) {
    if (out_total_advance) *out_total_advance = 0.0f;
    if (!utf8 || len == 0) return 0;
    CTFontRef base = get_ctfont(font_handle);
    if (!base) return 0;

    @autoreleasepool {
        NSString *str = [[NSString alloc] initWithBytes:utf8 length:len encoding:NSUTF8StringEncoding];
        if (!str) return 0;

        NSDictionary *attrs = @{ (id)kCTFontAttributeName : (__bridge id)base };
        NSAttributedString *astr = [[NSAttributedString alloc] initWithString:str attributes:attrs];
        CTLineRef line = CTLineCreateWithAttributedString((__bridge CFAttributedStringRef)astr);
        if (!line) return 0;

        double typographic_width = CTLineGetTypographicBounds(line, NULL, NULL, NULL);
        if (out_total_advance) *out_total_advance = (float)typographic_width;

        /* Map UTF-16 code-unit index -> UTF-8 byte offset quickly. */
        NSUInteger utf16_len = str.length;
        uint32_t *utf16_to_utf8 = (uint32_t *)calloc(utf16_len + 1, sizeof(uint32_t));
        if (utf16_to_utf8) {
            uint32_t b = 0;
            for (NSUInteger i = 0; i < utf16_len; i++) {
                utf16_to_utf8[i] = b;
                unichar c = [str characterAtIndex:i];
                if (c < 0x80) b += 1;
                else if (c < 0x800) b += 2;
                else if (c >= 0xD800 && c <= 0xDBFF && i + 1 < utf16_len) {
                    b += 4;
                    i++;
                    utf16_to_utf8[i] = b;
                } else b += 3;
            }
            utf16_to_utf8[utf16_len] = (uint32_t)len;
        }

        CFArrayRef runs = CTLineGetGlyphRuns(line);
        CFIndex run_count = CFArrayGetCount(runs);
        size_t written = 0;

        for (CFIndex r = 0; r < run_count; r++) {
            CTRunRef run = (CTRunRef)CFArrayGetValueAtIndex(runs, r);
            CFIndex gcount = CTRunGetGlyphCount(run);
            if (gcount <= 0) continue;

            CFDictionaryRef run_attrs = CTRunGetAttributes(run);
            CTFontRef run_font = (CTFontRef)CFDictionaryGetValue(run_attrs, kCTFontAttributeName);
            if (!run_font) run_font = base;
            uint32_t run_handle = intern_ctfont(run_font);

            CGGlyph *glyphs = (CGGlyph *)malloc(sizeof(CGGlyph) * (size_t)gcount);
            CGPoint *positions = (CGPoint *)malloc(sizeof(CGPoint) * (size_t)gcount);
            CGSize *advances = (CGSize *)malloc(sizeof(CGSize) * (size_t)gcount);
            CFIndex *indices = (CFIndex *)malloc(sizeof(CFIndex) * (size_t)gcount);

            if (glyphs && positions && advances && indices) {
                CTRunGetGlyphs(run, CFRangeMake(0, gcount), glyphs);
                CTRunGetPositions(run, CFRangeMake(0, gcount), positions);
                CTRunGetAdvances(run, CFRangeMake(0, gcount), advances);
                CTRunGetStringIndices(run, CFRangeMake(0, gcount), indices);

                for (CFIndex i = 0; i < gcount; i++) {
                    if (out_glyphs && written < cap) {
                        CFIndex idx = indices[i];
                        uint32_t u8 = (utf16_to_utf8 && idx >= 0 && (NSUInteger)idx <= utf16_len)
                            ? utf16_to_utf8[idx]
                            : 0;
                        out_glyphs[written].font_handle = run_handle;
                        out_glyphs[written].glyph_id = (uint16_t)glyphs[i];
                        out_glyphs[written].x = (float)positions[i].x;
                        out_glyphs[written].y = (float)positions[i].y;
                        out_glyphs[written].advance = (float)advances[i].width;
                        out_glyphs[written].utf8_byte_offset = u8;
                    }
                    written++;
                }
            }
            free(glyphs);
            free(positions);
            free(advances);
            free(indices);
        }

        free(utf16_to_utf8);
        CFRelease(line);
        return written;
    }
}

int tiwut_rasterize_glyph(
    uint32_t font_handle,
    uint16_t glyph_id,
    float scale,
    TiwutGlyphBitmap *out
) {
    if (!out) return -1;
    memset(out, 0, sizeof(*out));
    CTFontRef ct = get_ctfont(font_handle);
    if (!ct) return -1;

    if (scale < 0.5f) scale = 1.0f;
    CGGlyph g = (CGGlyph)glyph_id;
    CGRect bbox = CGRectZero;
    CTFontGetBoundingRectsForGlyphs(ct, kCTFontOrientationDefault, &g, &bbox, 1);

    if (bbox.size.width <= 0.01 || bbox.size.height <= 0.01) {
        return 0;
    }

    int32_t min_x = (int32_t)floor(bbox.origin.x * scale) - 1;
    int32_t min_y = (int32_t)floor(bbox.origin.y * scale) - 1;
    int32_t max_x = (int32_t)ceil((bbox.origin.x + bbox.size.width) * scale) + 1;
    int32_t max_y = (int32_t)ceil((bbox.origin.y + bbox.size.height) * scale) + 1;

    int32_t w = max_x - min_x;
    int32_t h = max_y - min_y;
    if (w <= 0 || h <= 0 || w > 1024 || h > 1024) return 0;

    CTFontSymbolicTraits traits = CTFontGetSymbolicTraits(ct);
    uint8_t is_color = (traits & kCTFontTraitColorGlyphs) != 0 ? 1 : 0;

    size_t len = is_color ? (size_t)w * (size_t)h * 4 : (size_t)w * (size_t)h;
    uint8_t *buf = (uint8_t *)calloc(len, 1);
    if (!buf) return -1;

    CGContextRef ctx = NULL;
    if (is_color) {
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        ctx = CGBitmapContextCreate(
            buf, (size_t)w, (size_t)h, 8, (size_t)w * 4, cs,
            kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little
        );
        CGColorSpaceRelease(cs);
    } else {
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceGray();
        ctx = CGBitmapContextCreate(buf, (size_t)w, (size_t)h, 8, (size_t)w, cs, kCGImageAlphaNone);
        CGColorSpaceRelease(cs);
    }

    if (!ctx) {
        free(buf);
        return -1;
    }

    CGContextSetAllowsAntialiasing(ctx, true);
    CGContextSetShouldAntialias(ctx, true);
    CGContextSetAllowsFontSmoothing(ctx, false);
    CGContextSetShouldSmoothFonts(ctx, false);

    if (!is_color) {
        CGContextSetGrayFillColor(ctx, 1.0, 1.0);
    }

    /* CoreGraphics y=0 is bottom; map glyph origin cleanly inside bitmap. */
    CGContextScaleCTM(ctx, scale, scale);
    CGPoint pos = CGPointMake(-(double)min_x / scale, -(double)min_y / scale);
    CTFontDrawGlyphs(ct, &g, &pos, 1, ctx);
    CGContextRelease(ctx);

    out->width = (uint32_t)w;
    out->height = (uint32_t)h;
    out->bearing_x = min_x;
    /* bearing_y = top offset above baseline in downward-Y screen space. */
    out->bearing_y = max_y;
    out->is_color = is_color;
    out->pixels = buf;
    out->pixels_len = len;
    return 1;
}

void tiwut_free_glyph_bitmap(uint8_t *pixels) {
    free(pixels);
}
