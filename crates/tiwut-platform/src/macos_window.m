#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <ImageIO/ImageIO.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

enum {
    TIWUT_EVT_NONE = 0,
    TIWUT_EVT_RESIZE = 1,
    TIWUT_EVT_MOUSE_MOVE = 2,
    TIWUT_EVT_MOUSE_DOWN = 3,
    TIWUT_EVT_MOUSE_UP = 4,
    TIWUT_EVT_SCROLL = 5,
    TIWUT_EVT_KEY_DOWN = 6,
    TIWUT_EVT_KEY_UP = 7,
    TIWUT_EVT_TEXT_INPUT = 8,
    TIWUT_EVT_CLOSE = 9,
    TIWUT_EVT_FOCUS = 10,
    TIWUT_EVT_WAKE = 11,
};

enum {
    TIWUT_MOD_SHIFT = 1 << 0,
    TIWUT_MOD_CTRL  = 1 << 1,
    TIWUT_MOD_ALT   = 1 << 2,
    TIWUT_MOD_CMD   = 1 << 3,
};

enum {
    TIWUT_CURSOR_DEFAULT = 0,
    TIWUT_CURSOR_POINTER = 1,
    TIWUT_CURSOR_TEXT    = 2,
    TIWUT_CURSOR_GRAB    = 3,
};

typedef struct {
    uint32_t kind;
    uint32_t button;
    uint32_t modifiers;
    uint32_t key_code;
    float x;
    float y;
    float dx;
    float dy;
    float scale;
    char text[64];
} TiwutNativeEvent;

typedef void (*TiwutEventCallback)(void *ctx, const TiwutNativeEvent *evt);

@interface TiwutContentView : NSView
@property (nonatomic, assign) void *cbCtx;
@property (nonatomic, assign) TiwutEventCallback cb;
@property (nonatomic, assign) const uint8_t *framePtr;
@property (nonatomic, assign) uint32_t frameWidth;
@property (nonatomic, assign) uint32_t frameHeight;
@property (nonatomic, assign) uint32_t currentCursor;
@property (nonatomic, strong) id<MTLDevice> mtlDevice;
@property (nonatomic, strong) id<MTLCommandQueue> mtlQueue;
@property (nonatomic, strong) id<MTLRenderPipelineState> mtlPipeline;
@property (nonatomic, strong) id<MTLTexture> mtlTexture;
@property (nonatomic, assign) uint32_t texWidth;
@property (nonatomic, assign) uint32_t texHeight;
@property (nonatomic, assign) BOOL metalEnabled;
@end

static NSString *const TIWUT_MSL_SHADER = @
"#include <metal_stdlib>\n"
"using namespace metal;\n"
"struct VOut { float4 pos [[position]]; float2 uv; };\n"
"vertex VOut tiwut_vs(uint vid [[vertex_id]]) {\n"
"  const float2 p[4] = { float2(-1, 1), float2(1, 1), float2(-1, -1), float2(1, -1) };\n"
"  const float2 t[4] = { float2(0, 0), float2(1, 0), float2(0, 1), float2(1, 1) };\n"
"  VOut o; o.pos = float4(p[vid], 0.0, 1.0); o.uv = t[vid]; return o;\n"
"}\n"
"fragment float4 tiwut_fs(VOut in [[stage_in]], texture2d<float> tex [[texture(0)]]) {\n"
"  constexpr sampler s(mag_filter::linear, min_filter::linear, address::clamp_to_edge);\n"
"  return tex.sample(s, in.uv);\n"
"}\n";

static uint32_t translate_mods(NSEventModifierFlags flags) {
    uint32_t m = 0;
    if (flags & NSEventModifierFlagShift) m |= TIWUT_MOD_SHIFT;
    if (flags & NSEventModifierFlagControl) m |= TIWUT_MOD_CTRL;
    if (flags & NSEventModifierFlagOption) m |= TIWUT_MOD_ALT;
    if (flags & NSEventModifierFlagCommand) m |= TIWUT_MOD_CMD;
    return m;
}

@implementation TiwutContentView

- (BOOL)isFlipped {
    return YES;
}

- (BOOL)acceptsFirstResponder {
    return YES;
}

- (BOOL)mouseDownCanMoveWindow {
    return NO;
}

- (CALayer *)makeBackingLayer {
    CAMetalLayer *ml = [CAMetalLayer layer];
    return ml;
}

- (void)setupMetal {
    id<MTLDevice> dev = MTLCreateSystemDefaultDevice();
    if (!dev) {
        self.metalEnabled = NO;
        return;
    }
    NSError *err = nil;
    id<MTLLibrary> lib = [dev newLibraryWithSource:TIWUT_MSL_SHADER options:nil error:&err];
    if (!lib) {
        self.metalEnabled = NO;
        return;
    }
    MTLRenderPipelineDescriptor *desc = [[MTLRenderPipelineDescriptor alloc] init];
    desc.vertexFunction = [lib newFunctionWithName:@"tiwut_vs"];
    desc.fragmentFunction = [lib newFunctionWithName:@"tiwut_fs"];
    desc.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
    id<MTLRenderPipelineState> pso = [dev newRenderPipelineStateWithDescriptor:desc error:&err];
    if (!pso) {
        self.metalEnabled = NO;
        return;
    }
    self.mtlDevice = dev;
    self.mtlQueue = [dev newCommandQueue];
    self.mtlPipeline = pso;
    self.wantsLayer = YES;
    self.layerContentsRedrawPolicy = NSViewLayerContentsRedrawDuringViewResize;
    CAMetalLayer *ml = (CAMetalLayer *)self.layer;
    ml.device = dev;
    ml.pixelFormat = MTLPixelFormatBGRA8Unorm;
    ml.framebufferOnly = YES;
    ml.displaySyncEnabled = YES;
    self.metalEnabled = YES;
}

- (void)presentMetalBGRA:(const uint8_t *)bgra width:(uint32_t)w height:(uint32_t)h {
    if (!self.metalEnabled || !bgra || w == 0 || h == 0) return;
    @autoreleasepool {
        CAMetalLayer *ml = (CAMetalLayer *)self.layer;
        CGFloat s = self.window ? self.window.backingScaleFactor : 2.0;
        if (ml.contentsScale != s) {
            ml.contentsScale = s;
        }
        CGSize targetSz = CGSizeMake((CGFloat)w, (CGFloat)h);
        if (!CGSizeEqualToSize(ml.drawableSize, targetSz)) {
            ml.drawableSize = targetSz;
        }
        if (!self.mtlTexture || self.texWidth != w || self.texHeight != h) {
            MTLTextureDescriptor *td = [MTLTextureDescriptor
                texture2DDescriptorWithPixelFormat:MTLPixelFormatBGRA8Unorm
                                             width:w
                                            height:h
                                         mipmapped:NO];
            td.usage = MTLTextureUsageShaderRead;
            self.mtlTexture = [self.mtlDevice newTextureWithDescriptor:td];
            self.texWidth = w;
            self.texHeight = h;
        }
        [self.mtlTexture replaceRegion:MTLRegionMake2D(0, 0, w, h)
                           mipmapLevel:0
                             withBytes:bgra
                           bytesPerRow:(NSUInteger)w * 4];
        id<CAMetalDrawable> drawable = [ml nextDrawable];
        if (!drawable) return;
        MTLRenderPassDescriptor *rp = [MTLRenderPassDescriptor renderPassDescriptor];
        rp.colorAttachments[0].texture = drawable.texture;
        rp.colorAttachments[0].loadAction = MTLLoadActionDontCare;
        rp.colorAttachments[0].storeAction = MTLStoreActionStore;
        id<MTLCommandBuffer> cb = [self.mtlQueue commandBuffer];
        id<MTLRenderCommandEncoder> enc = [cb renderCommandEncoderWithDescriptor:rp];
        [enc setRenderPipelineState:self.mtlPipeline];
        [enc setFragmentTexture:self.mtlTexture atIndex:0];
        [enc drawPrimitives:MTLPrimitiveTypeTriangleStrip vertexStart:0 vertexCount:4];
        [enc endEncoding];
        [cb presentDrawable:drawable];
        [cb commit];
    }
}

- (void)emitEvent:(TiwutNativeEvent)evt {
    if (self.cb) {
        self.cb(self.cbCtx, &evt);
    }
}

- (NSPoint)localPoint:(NSEvent *)event {
    NSPoint p = [self convertPoint:event.locationInWindow fromView:nil];
    return p;
}

- (void)drawRect:(NSRect)dirtyRect {
    (void)dirtyRect;
    if (self.metalEnabled) {
        if (self.framePtr && self.frameWidth > 0 && self.frameHeight > 0) {
            [self presentMetalBGRA:self.framePtr width:self.frameWidth height:self.frameHeight];
        }
        return;
    }
    if (!self.framePtr || self.frameWidth == 0 || self.frameHeight == 0) {
        [[NSColor colorWithRed:0.12 green:0.12 blue:0.12 alpha:1.0] setFill];
        NSRectFill(self.bounds);
        return;
    }

    CGContextRef ctx = [[NSGraphicsContext currentContext] CGContext];
    if (!ctx) return;

    size_t len = (size_t)self.frameWidth * (size_t)self.frameHeight * 4;
    CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
    CGDataProviderRef provider = CGDataProviderCreateWithData(NULL, self.framePtr, len, NULL);
    CGImageRef img = CGImageCreate(
        self.frameWidth,
        self.frameHeight,
        8,
        32,
        (size_t)self.frameWidth * 4,
        cs,
        kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little,
        provider,
        NULL,
        false,
        kCGRenderingIntentDefault
    );
    if (img) {
        CGContextSaveGState(ctx);
        /* View is flipped; flip CTM back so CGImageDrawRect renders upright. */
        CGContextTranslateCTM(ctx, 0.0, self.bounds.size.height);
        CGContextScaleCTM(ctx, 1.0, -1.0);
        CGContextSetInterpolationQuality(ctx, kCGInterpolationNone);
        CGContextDrawImage(ctx, CGRectMake(0, 0, self.bounds.size.width, self.bounds.size.height), img);
        CGContextRestoreGState(ctx);
        CGImageRelease(img);
    }
    CGDataProviderRelease(provider);
    CGColorSpaceRelease(cs);
}

- (void)setFrameSize:(NSSize)newSize {
    [super setFrameSize:newSize];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_RESIZE;
    evt.x = (float)newSize.width;
    evt.y = (float)newSize.height;
    CGFloat s = self.window ? self.window.backingScaleFactor : 2.0;
    evt.scale = (float)s;
    [self emitEvent:evt];
}

- (void)updateTrackingAreas {
    [super updateTrackingAreas];
    for (NSTrackingArea *ta in self.trackingAreas) {
        [self removeTrackingArea:ta];
    }
    NSTrackingArea *area = [[NSTrackingArea alloc]
        initWithRect:self.bounds
        options:(NSTrackingMouseMoved | NSTrackingActiveAlways | NSTrackingInVisibleRect)
        owner:self
        userInfo:nil];
    [self addTrackingArea:area];
}

- (void)mouseMoved:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_MOUSE_MOVE;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)mouseDragged:(NSEvent *)event {
    [self mouseMoved:event];
}

- (void)mouseDown:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_MOUSE_DOWN;
    evt.button = 1;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)mouseUp:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_MOUSE_UP;
    evt.button = 1;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)rightMouseDown:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_MOUSE_DOWN;
    evt.button = 2;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)rightMouseUp:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_MOUSE_UP;
    evt.button = 2;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)otherMouseDown:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_MOUSE_DOWN;
    evt.button = 3;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)otherMouseUp:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_MOUSE_UP;
    evt.button = 3;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)scrollWheel:(NSEvent *)event {
    NSPoint p = [self localPoint:event];
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_SCROLL;
    evt.x = (float)p.x;
    evt.y = (float)p.y;
    CGFloat mult = event.hasPreciseScrollingDeltas ? 1.0 : 18.0;
    evt.dx = (float)(event.scrollingDeltaX * mult);
    evt.dy = (float)(event.scrollingDeltaY * mult);
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

- (void)keyDown:(NSEvent *)event {
    uint32_t mods = translate_mods(event.modifierFlags);
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_KEY_DOWN;
    evt.key_code = (uint32_t)event.keyCode;
    evt.modifiers = mods;
    [self emitEvent:evt];

    if ((mods & (TIWUT_MOD_CMD | TIWUT_MOD_CTRL)) == 0 && event.characters.length > 0) {
        NSString *chars = event.characters;
        unichar ch = [chars characterAtIndex:0];
        /* Filter control characters & macOS function-key private unicode range */
        if (ch >= 0x20 && !(ch >= 0xF700 && ch <= 0xF8FF) && ch != 0x7F) {
            TiwutNativeEvent tevt = {0};
            tevt.kind = TIWUT_EVT_TEXT_INPUT;
            tevt.modifiers = mods;
            const char *u8 = [chars UTF8String];
            if (u8) {
                strncpy(tevt.text, u8, sizeof(tevt.text) - 1);
                [self emitEvent:tevt];
            }
        }
    }
}

- (void)keyUp:(NSEvent *)event {
    TiwutNativeEvent evt = {0};
    evt.kind = TIWUT_EVT_KEY_UP;
    evt.key_code = (uint32_t)event.keyCode;
    evt.modifiers = translate_mods(event.modifierFlags);
    [self emitEvent:evt];
}

@end

@interface TiwutWindowDelegate : NSObject <NSWindowDelegate>
@property (nonatomic, assign) void *cbCtx;
@property (nonatomic, assign) TiwutEventCallback cb;
@property (nonatomic, assign) int shouldQuit;
@end

@implementation TiwutWindowDelegate
- (BOOL)windowShouldClose:(NSWindow *)sender {
    (void)sender;
    if (self.cb) {
        TiwutNativeEvent evt = {0};
        evt.kind = TIWUT_EVT_CLOSE;
        self.cb(self.cbCtx, &evt);
    }
    self.shouldQuit = 1;
    return YES;
}

- (void)windowDidChangeBackingProperties:(NSNotification *)notification {
    NSWindow *w = (NSWindow *)notification.object;
    if (w && w.contentView && self.cb) {
        NSSize sz = w.contentView.bounds.size;
        TiwutNativeEvent evt = {0};
        evt.kind = TIWUT_EVT_RESIZE;
        evt.x = (float)sz.width;
        evt.y = (float)sz.height;
        evt.scale = (float)w.backingScaleFactor;
        self.cb(self.cbCtx, &evt);
    }
}
@end

typedef struct {
    NSWindow *window;
    TiwutContentView *view;
    TiwutWindowDelegate *delegate;
} TiwutWindowHandle;

void *tiwut_window_create(
    const char *title,
    float width,
    float height,
    void *cb_ctx,
    TiwutEventCallback cb
) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];

        NSWindowStyleMask mask =
            NSWindowStyleMaskTitled |
            NSWindowStyleMaskClosable |
            NSWindowStyleMaskMiniaturizable |
            NSWindowStyleMaskResizable |
            NSWindowStyleMaskFullSizeContentView;

        NSRect rect = NSMakeRect(0, 0, width, height);
        NSWindow *win = [[NSWindow alloc] initWithContentRect:rect
                                                   styleMask:mask
                                                     backing:NSBackingStoreBuffered
                                                       defer:NO];
        win.title = title ? [NSString stringWithUTF8String:title] : @"Tiwut Browser";
        win.titleVisibility = NSWindowTitleHidden;
        win.titlebarAppearsTransparent = YES;
        win.minSize = NSMakeSize(520, 380);
        win.backgroundColor = [NSColor colorWithRed:0.12 green:0.12 blue:0.12 alpha:1.0];
        [win center];

        TiwutContentView *view = [[TiwutContentView alloc] initWithFrame:rect];
        view.cbCtx = cb_ctx;
        view.cb = cb;
        view.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
        [view setupMetal];

        TiwutWindowDelegate *del = [[TiwutWindowDelegate alloc] init];
        del.cbCtx = cb_ctx;
        del.cb = cb;
        del.shouldQuit = 0;

        win.contentView = view;
        win.delegate = del;
        [win makeFirstResponder:view];
        [win makeKeyAndOrderFront:nil];
        [NSApp finishLaunching];
        [NSApp activateIgnoringOtherApps:YES];

        TiwutWindowHandle *h = (TiwutWindowHandle *)calloc(1, sizeof(TiwutWindowHandle));
        h->window = win;
        h->view = view;
        h->delegate = del;
        return h;
    }
}

void tiwut_window_get_size(void *handle, float *out_w, float *out_h, float *out_scale) {
    TiwutWindowHandle *h = (TiwutWindowHandle *)handle;
    if (!h) return;
    NSSize sz = h->view.bounds.size;
    if (out_w) *out_w = (float)sz.width;
    if (out_h) *out_h = (float)sz.height;
    if (out_scale) *out_scale = (float)h->window.backingScaleFactor;
}

void tiwut_window_present_bgra(void *handle, const uint8_t *bgra, uint32_t w, uint32_t h) {
    TiwutWindowHandle *wh = (TiwutWindowHandle *)handle;
    if (!wh) return;
    wh->view.framePtr = bgra;
    wh->view.frameWidth = w;
    wh->view.frameHeight = h;
    if (wh->view.metalEnabled) {
        [wh->view presentMetalBGRA:bgra width:w height:h];
    } else {
        [wh->view setNeedsDisplay:YES];
        [wh->view displayIfNeeded];
    }
}

uint8_t *tiwut_platform_decode_image(const uint8_t *bytes, size_t len, uint32_t *out_w, uint32_t *out_h) {
    if (!bytes || len == 0 || !out_w || !out_h) return NULL;
    @autoreleasepool {
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:len freeWhenDone:NO];
        CGImageSourceRef src = CGImageSourceCreateWithData((__bridge CFDataRef)data, NULL);
        if (!src) return NULL;
        CGImageRef img = CGImageSourceCreateImageAtIndex(src, 0, NULL);
        CFRelease(src);
        if (!img) return NULL;
        size_t w = CGImageGetWidth(img);
        size_t h = CGImageGetHeight(img);
        if (w == 0 || h == 0 || w > 8192 || h > 8192) {
            CGImageRelease(img);
            return NULL;
        }
        size_t total = w * h * 4;
        uint8_t *rgba = (uint8_t *)calloc(1, total);
        if (!rgba) {
            CGImageRelease(img);
            return NULL;
        }
        CGColorSpaceRef cs = CGColorSpaceCreateDeviceRGB();
        CGContextRef ctx = CGBitmapContextCreate(
            rgba, w, h, 8, w * 4, cs,
            kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big
        );
        CGColorSpaceRelease(cs);
        if (!ctx) {
            free(rgba);
            CGImageRelease(img);
            return NULL;
        }
        CGContextDrawImage(ctx, CGRectMake(0, 0, (CGFloat)w, (CGFloat)h), img);
        CGContextRelease(ctx);
        CGImageRelease(img);
        /* Un-premultiply straight RGBA8888 to match tiwut_gfx::DecodedImage. */
        for (size_t i = 0; i < total; i += 4) {
            uint8_t a = rgba[i + 3];
            if (a > 0 && a < 255) {
                uint32_t r = ((uint32_t)rgba[i] * 255U) / (uint32_t)a;
                uint32_t g = ((uint32_t)rgba[i + 1] * 255U) / (uint32_t)a;
                uint32_t b = ((uint32_t)rgba[i + 2] * 255U) / (uint32_t)a;
                rgba[i] = (uint8_t)(r > 255U ? 255U : r);
                rgba[i + 1] = (uint8_t)(g > 255U ? 255U : g);
                rgba[i + 2] = (uint8_t)(b > 255U ? 255U : b);
            }
        }
        *out_w = (uint32_t)w;
        *out_h = (uint32_t)h;
        return rgba;
    }
}

void tiwut_platform_free_image(uint8_t *rgba) {
    free(rgba);
}

void tiwut_window_set_title(void *handle, const char *title) {
    TiwutWindowHandle *wh = (TiwutWindowHandle *)handle;
    if (!wh || !title) return;
    @autoreleasepool {
        wh->window.title = [NSString stringWithUTF8String:title];
    }
}

void tiwut_window_set_cursor(void *handle, uint32_t cursor_kind) {
    TiwutWindowHandle *wh = (TiwutWindowHandle *)handle;
    if (!wh || wh->view.currentCursor == cursor_kind) return;
    wh->view.currentCursor = cursor_kind;
    switch (cursor_kind) {
        case TIWUT_CURSOR_POINTER:
            [[NSCursor pointingHandCursor] set];
            break;
        case TIWUT_CURSOR_TEXT:
            [[NSCursor IBeamCursor] set];
            break;
        case TIWUT_CURSOR_GRAB:
            [[NSCursor openHandCursor] set];
            break;
        default:
            [[NSCursor arrowCursor] set];
            break;
    }
}

void tiwut_window_begin_drag(void *handle) {
    TiwutWindowHandle *wh = (TiwutWindowHandle *)handle;
    if (!wh) return;
    NSEvent *evt = [NSApp currentEvent];
    if (evt && evt.type == NSEventTypeLeftMouseDown) {
        [wh->window performWindowDragWithEvent:evt];
    }
}

void tiwut_window_toggle_zoom(void *handle) {
    TiwutWindowHandle *wh = (TiwutWindowHandle *)handle;
    if (!wh) return;
    [wh->window zoom:nil];
}

int tiwut_window_poll_events(void *handle, int wait_until_event) {
    TiwutWindowHandle *wh = (TiwutWindowHandle *)handle;
    if (!wh) return -1;
    @autoreleasepool {
        NSDate *until = wait_until_event ? [NSDate distantFuture] : [NSDate distantPast];
        NSEvent *evt = [NSApp nextEventMatchingMask:NSEventMaskAny
                                          untilDate:until
                                             inMode:NSDefaultRunLoopMode
                                            dequeue:YES];
        if (evt) {
            if (evt.type == NSEventTypeApplicationDefined) {
                if (wh->view.cb) {
                    TiwutNativeEvent ne = {0};
                    ne.kind = TIWUT_EVT_WAKE;
                    wh->view.cb(wh->view.cbCtx, &ne);
                }
            } else {
                [NSApp sendEvent:evt];
            }
            /* Drain remaining immediately queued events so mouse/scroll stay silky smooth. */
            while ((evt = [NSApp nextEventMatchingMask:NSEventMaskAny
                                             untilDate:[NSDate distantPast]
                                                inMode:NSDefaultRunLoopMode
                                               dequeue:YES]) != nil) {
                if (evt.type == NSEventTypeApplicationDefined) {
                    if (wh->view.cb) {
                        TiwutNativeEvent ne = {0};
                        ne.kind = TIWUT_EVT_WAKE;
                        wh->view.cb(wh->view.cbCtx, &ne);
                    }
                } else {
                    [NSApp sendEvent:evt];
                }
            }
        }
        return wh->delegate.shouldQuit ? 1 : 0;
    }
}

void tiwut_window_wake(void) {
    @autoreleasepool {
        NSEvent *evt = [NSEvent otherEventWithType:NSEventTypeApplicationDefined
                                          location:NSZeroPoint
                                     modifierFlags:0
                                         timestamp:0
                                      windowNumber:0
                                           context:nil
                                           subtype:0
                                             data1:0
                                             data2:0];
        [NSApp postEvent:evt atStart:NO];
    }
}

void tiwut_clipboard_set(const char *utf8) {
    if (!utf8) return;
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        [pb clearContents];
        [pb setString:[NSString stringWithUTF8String:utf8] forType:NSPasteboardTypeString];
    }
}

char *tiwut_clipboard_get(void) {
    @autoreleasepool {
        NSPasteboard *pb = [NSPasteboard generalPasteboard];
        NSString *s = [pb stringForType:NSPasteboardTypeString];
        if (!s) return NULL;
        const char *u8 = [s UTF8String];
        if (!u8) return NULL;
        return strdup(u8);
    }
}

void tiwut_clipboard_free(char *s) {
    free(s);
}

int tiwut_macos_is_dark_mode(void) {
    @autoreleasepool {
        NSString *style = [[NSUserDefaults standardUserDefaults] stringForKey:@"AppleInterfaceStyle"];
        return (style && [style caseInsensitiveCompare:@"Dark"] == NSOrderedSame) ? 1 : 0;
    }
}
