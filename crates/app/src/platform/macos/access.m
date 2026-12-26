#include <unistd.h>
#import <AppKit/AppKit.h>

static NSString *const onboardingKey = @"MarkeFolderWelcomeV3";

bool arke_access_intro_needed(void) {
    @autoreleasepool {
        NSBundle *bundle = NSBundle.mainBundle;
        return [bundle.bundleURL.pathExtension isEqualToString:@"app"] &&
            (geteuid() == 0 || ![NSUserDefaults.standardUserDefaults boolForKey:onboardingKey]);
    }
}

static bool openSettings(void) {
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    NSURL *app = NSBundle.mainBundle.bundleURL;
    // Select this exact build for the user to drag onto the macOS list.
    if ([app.pathExtension isEqualToString:@"app"])
        [workspace activateFileViewerSelectingURLs:@[app]];
    for (NSString *address in @[
        @"x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles",
        @"x-apple.systempreferences:com.apple.preference.security",
        @"x-apple.systempreferences:"
    ]) {
        if ([workspace openURL:[NSURL URLWithString:address]]) return true;
    }
    NSAlert *error = [NSAlert new];
    error.messageText = @"Open System Settings manually";
    error.informativeText = @"Go to Privacy & Security → Full Disk Access. Add Marke from Finder, enable it, then quit and reopen Marke.";
    [error runModal];
    return false;
}

void arke_access_settings(void) {
    // Opening Finder and System Settings can generate focus events. Return
    // from the GPUI menu or button handler before changing applications.
    dispatch_async(dispatch_get_main_queue(), ^{ openSettings(); });
}

@interface ArkeFolderList : NSObject
@property(nonatomic,strong) NSStackView *stack;
@property(nonatomic,strong) NSMutableArray<NSURL *> *urls;
@property(nonatomic,strong) NSMutableArray<NSButton *> *checks;
@end

@implementation ArkeFolderList
- (void)addURL:(NSURL *)url standard:(BOOL)standard {
    NSUInteger i = [_urls indexOfObject:url];
    if (i != NSNotFound) {
        _checks[i].state = NSControlStateValueOn;
        return;
    }
    NSButton *box = [NSButton checkboxWithTitle:standard ? url.lastPathComponent : url.path
                                        target:nil action:nil];
    box.lineBreakMode = NSLineBreakByTruncatingMiddle;
    box.toolTip = url.path;
    box.state = NSControlStateValueOn;
    [_urls addObject:url];
    [_checks addObject:box];
    [_stack addArrangedSubview:box];
    [box.widthAnchor constraintLessThanOrEqualToConstant:364].active = YES;
}
- (void)choose:(id)sender {
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.canChooseDirectories = YES;
    panel.canChooseFiles = NO;
    panel.allowsMultipleSelection = YES;
    panel.prompt = @"Add folders";
    panel.message = @"Select folders on this Mac or a connected drive.";
    if ([panel runModal] != NSModalResponseOK) return;
    for (NSURL *url in panel.URLs) [self addURL:url standard:NO];
    [_stack layoutSubtreeIfNeeded];
    NSButton *last = _checks.lastObject;
    [last scrollRectToVisible:last.bounds];
}
- (NSView *)view {
    _urls = [NSMutableArray array];
    _checks = [NSMutableArray array];
    _stack = [NSStackView new];
    _stack.orientation = NSUserInterfaceLayoutOrientationVertical;
    _stack.alignment = NSLayoutAttributeLeading;
    _stack.spacing = 7;
    // Construct names without enumerating or probing any protected folders.
    NSURL *home = NSFileManager.defaultManager.homeDirectoryForCurrentUser;
    for (NSString *name in @[@"Desktop", @"Documents", @"Downloads", @"Pictures", @"Movies", @"Music"])
        [self addURL:[home URLByAppendingPathComponent:name isDirectory:YES] standard:YES];
    NSView *view = [[NSView alloc] initWithFrame:NSMakeRect(0,0,390,236)];
    NSScrollView *scroll = [[NSScrollView alloc] initWithFrame:NSMakeRect(0,56,390,180)];
    scroll.hasVerticalScroller = YES;
    scroll.drawsBackground = NO;
    _stack.translatesAutoresizingMaskIntoConstraints = NO;
    scroll.documentView = _stack;
    [_stack.widthAnchor constraintEqualToConstant:368].active = YES;
    [_stack.leadingAnchor constraintEqualToAnchor:scroll.contentView.leadingAnchor].active = YES;
    [_stack.topAnchor constraintEqualToAnchor:scroll.contentView.topAnchor].active = YES;
    [view addSubview:scroll];
    NSButton *add = [NSButton buttonWithTitle:@"Add folders or external drives…" target:self action:@selector(choose:)];
    [add sizeToFit];
    add.frameOrigin = NSMakePoint(0,23);
    [view addSubview:add];
    return view;
}
@end

static NSString *const pendingKey = @"ArkePendingFolders";
void arke_pending_folders(void (*selectPath)(const char *)) {
    @autoreleasepool {
        for (NSString *path in [NSUserDefaults.standardUserDefaults stringArrayForKey:pendingKey])
            selectPath(path.fileSystemRepresentation);
    }
}
void arke_folders_saved(void) {
    @autoreleasepool {
        [NSUserDefaults.standardUserDefaults removeObjectForKey:pendingKey];
        [NSUserDefaults.standardUserDefaults removeObjectForKey:@"MarkePendingHome"];
    }
}
bool marke_pending_home(void) {
    return [NSUserDefaults.standardUserDefaults boolForKey:@"MarkePendingHome"];
}
bool marke_is_root(void) { return geteuid() == 0; }
double marke_double_click_interval(void) { return NSEvent.doubleClickInterval; }

bool arke_access_intro(void) {
    @autoreleasepool {
        if (marke_is_root()) {
            NSAlert *root = [NSAlert new];
            root.alertStyle = NSAlertStyleCritical;
            root.messageText = @"Marke is running as root";
            root.informativeText = @"File operations can affect every account. Quit this session as soon as you finish.";
            [root addButtonWithTitle:@"Quit"];
            [root addButtonWithTitle:@"Continue as Root"];
            return [root runModal] != NSAlertSecondButtonReturn;
        }
        if (!arke_access_intro_needed()) return false;
        NSUserDefaults *defaults = NSUserDefaults.standardUserDefaults;
        NSAlert *alert = [NSAlert new];
        alert.messageText = @"Welcome to Marke";
        alert.informativeText =
            @"1. Selected folders — Pick common folders, other locations or external drives.\n\n"
             "2. My files — Search your home folder except Applications, Library and hidden folders.\n\n"
             "3. Full Disk Access — Open macOS settings for broader access, including private app data.\n\n"
             "The first two options replace your indexed folders. macOS may ask for permission. You can still browse other accessible locations.";
        [alert addButtonWithTitle:@"Selected Folders…"];
        [alert addButtonWithTitle:@"My Files"];
        [alert addButtonWithTitle:@"Full Disk Access…"];
        [alert addButtonWithTitle:@"Keep Current Settings"].keyEquivalent = @"\033";
        ArkeFolderList *list = [ArkeFolderList new];
        NSAlert *choose = [NSAlert new];
        choose.messageText = @"Choose folders to index";
        choose.informativeText = @"Marke remembers these folders for local search. Manage them in Settings → Search.";
        choose.accessoryView = [list view];
        [choose addButtonWithTitle:@"Use Selected Folders"];
        [choose addButtonWithTitle:@"Back"].keyEquivalent = @"\033";
        for (;;) {
            NSModalResponse choice = [alert runModal];
            BOOL quit = NO;
            if (choice == NSAlertFirstButtonReturn || choice == NSAlertSecondButtonReturn) {
                BOOL home = choice == NSAlertSecondButtonReturn;
                NSMutableArray *paths = [NSMutableArray array];
                if (home) {
                    [paths addObject:NSHomeDirectory()];
                } else {
                    if ([choose runModal] != NSAlertFirstButtonReturn) continue;
                    for (NSUInteger i = 0; i < list.urls.count; ++i)
                        if (list.checks[i].state == NSControlStateValueOn)
                            [paths addObject:list.urls[i].path];
                    if (!paths.count) { NSBeep(); continue; }
                }
                [defaults setBool:home forKey:@"MarkePendingHome"];
                [defaults setObject:paths forKey:pendingKey];
            } else if (choice == NSAlertThirdButtonReturn) {
                NSAlert *confirm = [NSAlert new];
                confirm.messageText = @"Allow broader access to your Mac?";
                confirm.informativeText = @"Marke will quit. Drag Marke from Finder into Full Disk Access, enable it and reopen Marke. This leaves your search folders unchanged. Set them in Settings → Search.";
                [confirm addButtonWithTitle:@"Open Settings and Quit"];
                [confirm addButtonWithTitle:@"Back"].keyEquivalent = @"\033";
                if ([confirm runModal] != NSAlertFirstButtonReturn || !openSettings()) continue;
                quit = YES;
            } else if (choice != NSAlertFirstButtonReturn + 3) return false;
            [defaults setBool:YES forKey:onboardingKey];
            return quit;
        }
    }
}

// Arke runs outside App Sandbox. Use Foundation's ordinary bookmark with
// implicit access where available. TCC retains control of protected locations.
void arke_folder_bookmark(const char *path, void *context, void (*save)(void *, const char *)) {
    @autoreleasepool {
        NSURL *url = [NSURL fileURLWithFileSystemRepresentation:path isDirectory:YES relativeToURL:nil];
        NSData *data = [url bookmarkDataWithOptions:0 includingResourceValuesForKeys:nil relativeToURL:nil error:nil];
        if (data) save(context, [data base64EncodedStringWithOptions:0].UTF8String);
    }
}

bool arke_restore_folder(const char *path, const char *encoded) {
    @autoreleasepool {
        NSData *data = [[NSData alloc] initWithBase64EncodedString:@(encoded) options:0];
        if (!data) return false;
        NSURL *url = [NSURL URLByResolvingBookmarkData:data
            options:NSURLBookmarkResolutionWithoutUI | NSURLBookmarkResolutionWithoutMounting
            relativeToURL:nil bookmarkDataIsStale:NULL error:nil];
        return url.isFileURL && strcmp(path, url.fileSystemRepresentation) == 0;
    }
}

uint32_t marke_effective_uid(void) { return geteuid(); }

void marke_open_trash(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        NSURL *url = [NSURL fileURLWithPath:[NSHomeDirectory() stringByAppendingPathComponent:@".Trash"] isDirectory:YES];
        NSURL *finder = [NSWorkspace.sharedWorkspace URLForApplicationWithBundleIdentifier:@"com.apple.finder"];
        if (!finder) return;
        [NSWorkspace.sharedWorkspace openURLs:@[url] withApplicationAtURL:finder
            configuration:NSWorkspaceOpenConfiguration.configuration
            completionHandler:^(NSRunningApplication *app, NSError *error) {
                if (error) dispatch_async(dispatch_get_main_queue(), ^{
                    NSAlert *alert = [NSAlert new];
                    alert.messageText = @"Open Trash from the Dock";
                    alert.informativeText = @"Click the Trash icon in the Dock to manage items in Finder.";
                    [alert runModal];
                });
            }];
    });
}
