#import <AppKit/AppKit.h>

static NSMenu *submenu(NSMenu *bar, NSString *title) {
    NSMenuItem *item = [bar addItemWithTitle:title action:NULL keyEquivalent:@""];
    NSMenu *menu = [[NSMenu alloc] initWithTitle:title];
    item.submenu = menu;
    return menu;
}

void genoryn_menu(void) {
    @autoreleasepool {
        NSMenu *bar = [NSMenu new];
        NSMenu *app = submenu(bar, @"Genoryn Krypton");
        [app addItemWithTitle:@"About Genoryn Krypton" action:@selector(orderFrontStandardAboutPanel:) keyEquivalent:@""];
        [app addItem:NSMenuItem.separatorItem];
        [app addItemWithTitle:@"Hide Genoryn Krypton" action:@selector(hide:) keyEquivalent:@"h"];
        [app addItemWithTitle:@"Quit Genoryn Krypton" action:@selector(terminate:) keyEquivalent:@"q"];
        NSMenu *edit = submenu(bar, @"Edit");
        [edit addItemWithTitle:@"Undo" action:@selector(undo:) keyEquivalent:@"z"];
        [edit addItemWithTitle:@"Redo" action:@selector(redo:) keyEquivalent:@"Z"];
        [edit addItem:NSMenuItem.separatorItem];
        [edit addItemWithTitle:@"Cut" action:@selector(cut:) keyEquivalent:@"x"];
        [edit addItemWithTitle:@"Copy" action:@selector(copy:) keyEquivalent:@"c"];
        [edit addItemWithTitle:@"Paste" action:@selector(paste:) keyEquivalent:@"v"];
        [edit addItemWithTitle:@"Select All" action:@selector(selectAll:) keyEquivalent:@"a"];
        NSMenu *windows = submenu(bar, @"Window");
        [windows addItemWithTitle:@"Minimize" action:@selector(performMiniaturize:) keyEquivalent:@"m"];
        [windows addItemWithTitle:@"Close Window" action:@selector(performClose:) keyEquivalent:@"w"];
        [windows addItemWithTitle:@"Bring All to Front" action:@selector(arrangeInFront:) keyEquivalent:@""];
        NSApp.windowsMenu = windows;
        NSApp.mainMenu = bar;
    }
}
