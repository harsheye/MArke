// AppKit owns the preview panel. Only the main thread touches its responder chain.
#import <AppKit/AppKit.h>
#import <Quartz/Quartz.h>
#import <QuickLookThumbnailing/QuickLookThumbnailing.h>

@interface ArkePreview : NSResponder <QLPreviewPanelDataSource, QLPreviewPanelDelegate>
@property(copy) NSArray<NSURL *> *items;
@property(weak) NSResponder *owner;
@property NSInteger index;
@end

@implementation ArkePreview
- (BOOL)acceptsPreviewPanelControl:(QLPreviewPanel *)panel { return self.items.count > 0; }
- (void)beginPreviewPanelControl:(QLPreviewPanel *)panel {
    panel.dataSource = self;
    panel.delegate = self;
    [panel reloadData];
    panel.currentPreviewItemIndex = self.index;
}
- (void)endPreviewPanelControl:(QLPreviewPanel *)panel {
    panel.delegate = nil;
    panel.dataSource = nil;
    self.items = nil;
}
- (NSInteger)numberOfPreviewItemsInPreviewPanel:(QLPreviewPanel *)panel {
    return self.items.count;
}
- (id<QLPreviewItem>)previewPanel:(QLPreviewPanel *)panel previewItemAtIndex:(NSInteger)i {
    return (NSUInteger)i < self.items.count ? self.items[i] : nil;
}
- (BOOL)previewPanel:(QLPreviewPanel *)panel handleEvent:(NSEvent *)event {
    if (event.type != NSEventTypeKeyDown) return NO;
    if (event.keyCode == 49 || event.keyCode == 53) {
        [panel orderOut:nil];
        return YES;
    }
    return NO;
}
@end

static NSURL *fileURL(const char *path) {
    return [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
}

bool arke_preview(const char *const *paths, size_t count, size_t selected) {
    if (![NSThread isMainThread] || !NSApp || !count || selected >= count) return false;
    @autoreleasepool {
        static ArkePreview *controller;
        QLPreviewPanel *panel = [QLPreviewPanel sharedPreviewPanel];
        if (panel.visible) {
            [panel orderOut:nil];
            return true;
        }
        NSWindow *window = NSApp.keyWindow ?: NSApp.mainWindow ?: NSApp.orderedWindows.firstObject;
        if (!window || !panel) return false;
        if (!controller) controller = [ArkePreview new];
        NSResponder *responder = window.firstResponder ?: window;
        if (controller.owner != responder) {
            if (controller.owner.nextResponder == controller)
                controller.owner.nextResponder = controller.nextResponder;
            controller.owner = responder;
            controller.nextResponder = responder.nextResponder;
            responder.nextResponder = controller;
        }
        NSMutableArray *urls = [NSMutableArray arrayWithCapacity:count];
        for (size_t i = 0; i < count; ++i) [urls addObject:fileURL(paths[i])];
        controller.items = urls;
        controller.index = selected;
        // AppKit can synchronously dispatch focus changes. Leave GPUI's key
        // handler before presenting the panel so its window is free to redraw.
        dispatch_async(dispatch_get_main_queue(), ^{
            [panel makeKeyAndOrderFront:nil];
            [panel updateController];
            if (panel.currentController == controller) {
                [panel reloadData];
                panel.currentPreviewItemIndex = selected;
            } else {
                NSLog(@"Arke preview controller unavailable (main %@, key %@)",NSApp.mainWindow.class,NSApp.keyWindow.class);
                [panel orderOut:nil];
            }
        });
        return true;
    }
}

// Rust supplies a bounded RGBA buffer. Callbacks never capture the caller's buffer.
static CGContextRef context(uint8_t *pixels, unsigned w, unsigned h) {
    CGColorSpaceRef color = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGContextRef ctx = CGBitmapContextCreate(pixels,w,h,8,w*4,color,
        kCGImageAlphaPremultipliedLast | kCGBitmapByteOrder32Big);
    CGColorSpaceRelease(color);
    return ctx;
}

bool arke_thumbnail(const char *path, unsigned side, uint8_t *pixels, unsigned *size) {
    if ([NSThread isMainThread] || !side) return false;
    @autoreleasepool {
        NSURL *url = fileURL(path);
        NSNumber *regular = nil;
        if (![url getResourceValue:&regular forKey:NSURLIsRegularFileKey error:nil] || !regular.boolValue)
            return false;
        QLThumbnailGenerator *generator = [QLThumbnailGenerator sharedGenerator];
        QLThumbnailGenerationRequest *request = [[QLThumbnailGenerationRequest alloc]
            initWithFileAtURL:url size:CGSizeMake(side,side) scale:1.0
            representationTypes:QLThumbnailGenerationRequestRepresentationTypeThumbnail];
        dispatch_semaphore_t ready = dispatch_semaphore_create(0);
        __block QLThumbnailRepresentation *result = nil;
        [generator generateBestRepresentationForRequest:request completionHandler:
            ^(QLThumbnailRepresentation *image, NSError *error) {
                result = error ? nil : image;
                dispatch_semaphore_signal(ready);
            }];
        if (dispatch_semaphore_wait(ready, dispatch_time(DISPATCH_TIME_NOW, 5*NSEC_PER_SEC))) {
            [generator cancelRequest:request];
            return false;
        }
        CGImageRef image = result.CGImage;
        if (!image) return false;
        size_t w = CGImageGetWidth(image), h = CGImageGetHeight(image);
        if (!w || !h || w > side || h > side) return false;
        CGContextRef ctx = context(pixels,w,h);
        if (!ctx) return false;
        CGContextDrawImage(ctx,CGRectMake(0,0,w,h),image);
        CGContextRelease(ctx);
        size[0] = w; size[1] = h;
        return true;
    }
}

unsigned arke_pdf(const char *path, unsigned page, unsigned maxW, unsigned maxH,
                  uint8_t *pixels, unsigned *size) {
    @autoreleasepool {
        CGPDFDocumentRef doc = CGPDFDocumentCreateWithURL((__bridge CFURLRef)fileURL(path));
        if (!doc) return 0;
        unsigned pages = CGPDFDocumentGetNumberOfPages(doc);
        CGPDFPageRef item = page < pages ? CGPDFDocumentGetPage(doc,(size_t)page+1) : NULL;
        if (!item || !CGPDFDocumentIsUnlocked(doc)) { CGPDFDocumentRelease(doc); return 0; }
        CGRect box = CGPDFPageGetBoxRect(item,kCGPDFCropBox);
        bool rotated = CGPDFPageGetRotationAngle(item) % 180 != 0;
        double width = rotated ? box.size.height : box.size.width;
        double height = rotated ? box.size.width : box.size.height;
        if (!(width>0 && height>0 && isfinite(width) && isfinite(height))) {
            CGPDFDocumentRelease(doc); return 0;
        }
        double scale = fmin(maxW/width,maxH/height);
        size[0] = fmin(maxW,fmax(1,round(width*scale)));
        size[1] = fmin(maxH,fmax(1,round(height*scale)));
        CGContextRef ctx = context(pixels,size[0],size[1]);
        if (!ctx) { CGPDFDocumentRelease(doc); return 0; }
        CGRect area = CGRectMake(0,0,size[0],size[1]);
        CGContextSetRGBFillColor(ctx,1,1,1,1);
        CGContextFillRect(ctx,area);
        CGContextConcatCTM(ctx,CGPDFPageGetDrawingTransform(item,kCGPDFCropBox,area,0,true));
        CGContextDrawPDFPage(ctx,item);
        CGContextRelease(ctx);
        CGPDFDocumentRelease(doc);
        return pages;
    }
}
