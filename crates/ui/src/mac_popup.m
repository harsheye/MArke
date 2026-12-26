#import <AppKit/AppKit.h>

// GPUI supplies an NSView. Capture its window number while the view is alive.
// Delayed placement resolves it again because the popup may already be closed.
NSInteger marke_window(void *view) {
    return [(__bridge NSView *)view window].windowNumber;
}
static NSScreen *ownerScreen(void) {
    return NSApp.mainWindow.screen ?: NSScreen.mainScreen;
}
void marke_screen(int *r, float *scale) {
    NSScreen *screen = ownerScreen();
    NSRect f = screen.frame, w = screen.visibleFrame;
    *scale = screen.backingScaleFactor;
    r[0] = NSWidth(f) * *scale;
    r[1] = NSHeight(f) * *scale;
    r[2] = (NSMinX(w)-NSMinX(f)) * *scale;
    r[3] = (NSMaxY(f)-NSMaxY(w)) * *scale;
    r[4] = (NSMaxX(w)-NSMinX(f)) * *scale;
    r[5] = (NSMaxY(f)-NSMinY(w)) * *scale;
}
void marke_position(NSInteger number,int x,int y,int width,int height) {
    NSWindow *window = [NSApp windowWithWindowNumber:number];
    if (!window || window.level != NSPopUpMenuWindowLevel) return;
    NSScreen *screen = ownerScreen();
    CGFloat scale = screen.backingScaleFactor;
    NSRect f = NSMakeRect(NSMinX(screen.frame)+x/scale,NSMaxY(screen.frame)-(y+height)/scale,width/scale,height/scale);
    // Keep keyboard focus in the owner through mouse-up. Losing it dismisses
    // the menu before GPUI dispatches the clicked command.
    if ([window isKindOfClass:NSPanel.class]) {
        ((NSPanel *)window).becomesKeyOnlyIfNeeded = YES;
    }
    window.hidesOnDeactivate = YES;
    window.hasShadow = YES;
    window.opaque = NO;
    window.backgroundColor = NSColor.clearColor;
    if (!NSEqualRects(window.frame,f)) [window setFrame:f display:YES];
    if (NSApp.active && !window.visible) [window orderFront:nil];
}
void marke_ignore(NSInteger number) {
    [NSApp windowWithWindowNumber:number].ignoresMouseEvents = YES;
}
bool marke_active(NSInteger number) {
    return NSApp.active && NSApp.keyWindow.windowNumber == number;
}
