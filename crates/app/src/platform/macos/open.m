#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>

static NSURL *fileURL(const char *path) {
    return [NSURL fileURLWithFileSystemRepresentation:path isDirectory:NO relativeToURL:nil];
}

static void chooseApp(NSURL *file);

static void launch(NSURL *file, NSURL *app) {
    NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
    if (!app) {
        app = [workspace URLForApplicationToOpenURL:file];
        if (!app) { chooseApp(file); return; }
    }
    if ([app isEqual:NSBundle.mainBundle.bundleURL]) { chooseApp(file); return; }
    NSWorkspaceOpenConfiguration *config = NSWorkspaceOpenConfiguration.configuration;
    config.activates = YES;
    [workspace openURLs:@[file] withApplicationAtURL:app configuration:config
      completionHandler:^(NSRunningApplication *running, NSError *error) {
        if (running || !error || error.code == NSUserCancelledError) return;
        dispatch_async(dispatch_get_main_queue(), ^{
            NSAlert *alert = [NSAlert new];
            alert.messageText = [NSString stringWithFormat:@"Couldn’t open “%@”", file.lastPathComponent];
            alert.informativeText = error.localizedDescription;
            [alert addButtonWithTitle:@"Cancel"];
            [alert addButtonWithTitle:@"Choose Another App…"];
            if ([alert runModal] == NSAlertSecondButtonReturn) chooseApp(file);
        });
    }];
}

static void chooseApp(NSURL *file) {
    NSOpenPanel *picker = NSOpenPanel.openPanel;
    picker.title = [NSString stringWithFormat:@"Open “%@” with", file.lastPathComponent];
    picker.prompt = @"Open";
    picker.directoryURL = [NSURL fileURLWithPath:@"/Applications" isDirectory:YES];
    picker.allowedContentTypes = @[UTTypeApplicationBundle];
    picker.canChooseDirectories = NO;
    picker.canChooseFiles = YES;
    picker.allowsMultipleSelection = NO;
    [picker beginWithCompletionHandler:^(NSModalResponse result) {
        if (result == NSModalResponseOK && picker.URL) launch(file, picker.URL);
    }];
}

// Copy the paths before returning to the Rust shell worker.
void marke_open_item(const char *path, const char *application, bool reveal, bool choose) {
    @autoreleasepool {
        NSURL *file = fileURL(path);
        NSURL *app = application ? [NSURL fileURLWithFileSystemRepresentation:application
                                             isDirectory:YES relativeToURL:nil] : nil;
        dispatch_async(dispatch_get_main_queue(), ^{
            if (reveal) [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[file]];
            else if (choose) chooseApp(file);
            else launch(file, app);
        });
    }
}

void marke_type_apps(const char *path, void *context,
                     void (*push)(void *, const char *, const char *)) {
    @autoreleasepool {
        NSURL *file = fileURL(path);
        NSWorkspace *workspace = NSWorkspace.sharedWorkspace;
        NSMutableOrderedSet *apps = [NSMutableOrderedSet orderedSet];
        NSURL *preferred = [workspace URLForApplicationToOpenURL:file];
        if (preferred) [apps addObject:preferred];
        [apps addObjectsFromArray:[workspace URLsForApplicationsToOpenURL:file]];
        for (NSURL *url in apps) {
            if (!url.isFileURL || [url isEqual:NSBundle.mainBundle.bundleURL]) continue;
            NSString *name = [NSFileManager.defaultManager displayNameAtPath:url.path];
            push(context, url.path.UTF8String, name.stringByDeletingPathExtension.UTF8String);
        }
    }
}
