// Finder layout for the read-only installer. Runs on the mounted staging
// volume, without a GUI session, Finder automation or user preferences.
#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
#import <CoreServices/CoreServices.h>
#import <ImageIO/ImageIO.h>

enum { Width = 680, Height = 400, IconY = 158, Inset = 164 };

static void requireOK(BOOL ok, const char *step) {
    if (!ok) {
        fprintf(stderr, "DMG layout: %s failed\n", step);
        exit(1);
    }
}

static void background(NSURL *url) {
    CGColorSpaceRef rgb = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
    CGImageDestinationRef tiff = CGImageDestinationCreateWithURL(
        (__bridge CFURLRef)url, CFSTR("public.tiff"), 2, NULL);
    requireOK(tiff != NULL, "open TIFF");
    for (int scale = 1; scale <= 2; scale++) {
        CGContextRef c = CGBitmapContextCreate(NULL, Width*scale, Height*scale, 8, 0,
                                               rgb, (CGBitmapInfo)kCGImageAlphaNoneSkipLast);
        requireOK(c != NULL, "create background");
        CGContextScaleCTM(c, scale, scale);
        CGContextTranslateCTM(c, 0, Height);
        CGContextScaleCTM(c, 1, -1);
        const CGFloat colors[] = {
            .37,.267,.133,1,  .156,.134,.107,1,  .082,.082,.09,1,  .061,.06,.065,1
        };
        const CGFloat stops[] = {0, .37, .71, 1};
        CGGradientRef gradient = CGGradientCreateWithColorComponents(rgb, colors, stops, 4);
        CGContextDrawLinearGradient(c, gradient, CGPointZero, CGPointMake(Width,Height), 3);
        CGGradientRelease(gradient);

        // Finder draws black labels over picture backgrounds even in dark
        // mode. Keep the native text legible on a soft band of reflected gold.
        const CGFloat gold[] = {
            1,.76,.33,0,  1,.8,.42,.22,  1,.83,.54,.79,  1,.8,.43,.47,  .68,.44,.16,0
        };
        const CGFloat levels[] = {0, .24, .50, .70, 1};
        gradient = CGGradientCreateWithColorComponents(rgb, gold, levels, 5);
        CGContextDrawLinearGradient(c, gradient, CGPointMake(0, 130), CGPointMake(0, 346), 0);
        CGGradientRelease(gradient);
        for (int i = 0; i < 26; i++) {
            CGFloat t = i / 25.0;
            CGContextSetRGBStrokeColor(c, 1, .77, .37, .035 + .25*(1-t)*(1-t));
            CGContextSetLineWidth(c, .8);
            CGContextMoveToPoint(c, -2, 290 + 112*t);
            CGContextAddCurveToPoint(c, 220, 385-70*t, 435, 265+184*t, Width+2, 311-26*t);
            CGContextStrokePath(c);
        }
        // The two actual Finder icons remain the only drag targets.
        CGContextSetLineCap(c, kCGLineCapRound);
        CGContextSetLineJoin(c, kCGLineJoinRound);
        CGContextSetLineWidth(c, 4);
        CGContextSetRGBStrokeColor(c, 1, .81, .44, .96);
        CGFloat mid = Width/2;
        CGContextMoveToPoint(c, mid-46, IconY);
        CGContextAddLineToPoint(c, mid+46, IconY);
        CGContextMoveToPoint(c, mid+29, IconY-17);
        CGContextAddLineToPoint(c, mid+46, IconY);
        CGContextAddLineToPoint(c, mid+29, IconY+17);
        CGContextStrokePath(c);

        CGImageRef image = CGBitmapContextCreateImage(c);
        NSDictionary *options = @{ (id)kCGImagePropertyDPIWidth: @(72*scale),
                                   (id)kCGImagePropertyDPIHeight: @(72*scale) };
        CGImageDestinationAddImage(tiff, image, (__bridge CFDictionaryRef)options);
        CGImageRelease(image);
        CGContextRelease(c);
    }
    requireOK(CGImageDestinationFinalize(tiff), "write TIFF");
    CFRelease(tiff);
    CGColorSpaceRelease(rgb);
}

// Finder's icvp property uses an AliasRecord, not an NSURL bookmark.
// Generate it on the final filesystem so volume identity and file ID survive.
static NSData *aliasFor(NSURL *url) {
    AliasHandle alias = NULL;
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    FSRef ref;
    requireOK(CFURLGetFSRef((__bridge CFURLRef)url, &ref) &&
              FSNewAliasMinimal(&ref, &alias) == noErr,
              "create background alias");
    NSMutableData *data = [NSMutableData dataWithBytes:*alias length:GetAliasSize(alias)];
    DisposeHandle((Handle)alias);
#pragma clang diagnostic pop
    // Remove the builder's mount path and backing disk-image alias. Only the
    // volume identity, file ID and volume-relative path belong in the DMG.
    UInt8 *bytes = data.mutableBytes;
    requireOK(data.length >= 154 && OSReadBigInt16(bytes, 6) == 2, "alias version");
    size_t end = 150; // v2 fixed header followed by even-padded TLVs
    while (end + 4 <= data.length) {
        uint16_t tag = OSReadBigInt16(bytes, end);
        if (tag == 19 || tag == 20 || tag == UINT16_MAX) break;
        size_t length = OSReadBigInt16(bytes, end + 2);
        end += 4 + length + (length & 1);
    }
    requireOK(end + 4 <= data.length && end + 4 <= UINT16_MAX, "alias fields");
    OSWriteBigInt16(bytes, 4, end + 4);
    OSWriteBigInt32(bytes, end, 0xffff0000);
    data.length = end + 4;
    return data;
}

static void word(NSMutableData *out, uint32_t value) {
    value = CFSwapInt32HostToBig(value);
    [out appendBytes:&value length:4];
}

static void record(NSMutableData *leaf, NSString *name, const char *key, NSData *value) {
    word(leaf, (uint32_t)name.length);
    [leaf appendData:[name dataUsingEncoding:NSUTF16BigEndianStringEncoding]];
    [leaf appendBytes:key length:4];
    [leaf appendBytes:"blob" length:4];
    word(leaf, (uint32_t)value.length);
    [leaf appendData:value];
}

static NSData *plist(NSDictionary *value) {
    return [NSPropertyListSerialization dataWithPropertyList:value
        format:NSPropertyListBinaryFormat_v1_0 options:0 error:NULL];
}

static NSData *position(unsigned x) {
    NSMutableData *data = [NSMutableData data];
    word(data, x);
    word(data, IconY);
    word(data, 0xffffffff);
    word(data, 0xffff0000);
    return data;
}

// Fixed, single-leaf Finder store. Bud1 offsets exclude the first four bytes.
// Block 0 = allocator (2 KiB), 1 = DSDB header (32 B), 2 = leaf (4 KiB).
// Format reference: https://github.com/dmgbuild/ds_store
static NSData *finderStore(NSData *alias) {
    NSMutableData *file = [NSMutableData data];
    word(file, 1);
    [file appendBytes:"Bud1" length:4];
    word(file, 2048);
    word(file, 2048);
    word(file, 2048);
    file.length = 4 + 32;
    word(file, 2);
    word(file, 0); // leaf root
    word(file, 6); // records
    word(file, 1); // nodes
    word(file, 4096);
    file.length = 4 + 2048;
    word(file, 3);
    word(file, 0);
    word(file, 2048 | 11);
    word(file, 32 | 5);
    word(file, 4096 | 12);
    file.length = 4 + 2048 + 8 + 256*4;
    word(file, 1);
    [file appendBytes:"\004DSDB" length:5];
    word(file, 1);
    for (unsigned i = 0; i < 32; i++) {
        BOOL available = (i >= 6 && i <= 10) || (i >= 13 && i < 31);
        word(file, available);
        if (available) word(file, 1u << i);
    }

    file.length = 4 + 4096;
    word(file, 0);
    word(file, 6);
    record(file, @".", "bwsp", plist(@{
        @"WindowBounds": [NSString stringWithFormat:@"{{240, 160}, {%d, %d}}", Width, Height],
        @"ShowStatusBar": @NO, @"ShowToolbar": @NO, @"ShowTabView": @NO,
        @"ShowPathbar": @NO, @"ShowSidebar": @NO, @"ContainerShowSidebar": @NO,
        @"PreviewPaneVisibility": @NO, @"SidebarWidth": @0
    }));
    word(file, 1);
    [file appendBytes:"\0.icvltypeicnv" length:14];
    record(file, @".", "icvp", plist(@{
        @"viewOptionsVersion": @1, @"backgroundType": @2, @"backgroundImageAlias": alias,
        @"backgroundColorRed": @0.12, @"backgroundColorGreen": @0.11, @"backgroundColorBlue": @0.10,
        @"showIconPreview": @YES,
        @"arrangeBy": @"none", @"iconSize": @120.0, @"textSize": @14.0,
        @"labelOnBottom": @YES, @"showItemInfo": @NO,
        @"gridSpacing": @100.0, @"gridOffsetX": @0.0, @"gridOffsetY": @0.0,
        @"scrollPositionX": @0.0, @"scrollPositionY": @0.0
    }));
    word(file, 1);
    [file appendBytes:"\0.vSrnlong" length:10];
    word(file, 1);
    record(file, @"Applications", "Iloc", position(Width-Inset));
    record(file, @"OpenPlayer.app", "Iloc", position(Inset));
    requireOK(file.length <= 4 + 8192, "Finder page size");
    file.length = 4 + 8192;
    return file;
}

int main(int argc, char **argv) {
    @autoreleasepool {
        requireOK(argc == 2, "mount point argument");
        NSURL *root = [NSURL fileURLWithFileSystemRepresentation:argv[1] isDirectory:YES relativeToURL:nil];
        NSURL *art = [root URLByAppendingPathComponent:@".background.tiff"];
        background(art);
        NSURL *store = [root URLByAppendingPathComponent:@".DS_Store"];
        requireOK([finderStore(aliasFor(art)) writeToURL:store atomically:YES], "save Finder layout");
    }
    return 0;
}
