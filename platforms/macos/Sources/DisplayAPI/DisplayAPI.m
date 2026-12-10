#import "DisplayAPI.h"
@interface CGVirtualDisplayMode : NSObject
- (instancetype)initWithWidth:(unsigned int)width height:(unsigned int)height refreshRate:(double)refreshRate;
@end
@interface CGVirtualDisplaySettings : NSObject
@property(nonatomic) unsigned int hiDPI;
@property(nonatomic, copy) NSArray *modes;
@end
@interface CGVirtualDisplayDescriptor : NSObject
@property(nonatomic,copy) NSString *name;
@property(nonatomic) unsigned int maxPixelsWide;
@property(nonatomic) unsigned int maxPixelsHigh;
@property(nonatomic) CGSize sizeInMillimeters;
@property(nonatomic) CGPoint redPrimary;
@property(nonatomic) CGPoint greenPrimary;
@property(nonatomic) CGPoint bluePrimary;
@property(nonatomic) CGPoint whitePoint;
@property(nonatomic) unsigned int vendorID;
@property(nonatomic) unsigned int productID;
@property(nonatomic) unsigned int serialNum;
@property(nonatomic,strong) dispatch_queue_t queue;
@end
@interface CGVirtualDisplay : NSObject
@property(nonatomic,readonly) unsigned int displayID;
- (instancetype)initWithDescriptor:(CGVirtualDisplayDescriptor *)descriptor;
- (BOOL)applySettings:(CGVirtualDisplaySettings *)settings;
@end
void *TKDisplayCreate(NSString *name,uint32_t width,uint32_t height,double hz,bool hiDPI,uint32_t serial) {
    if (!NSClassFromString(@"CGVirtualDisplay") || width<200 || height<200 || width>8192 || height>8192 || hz<24 || hz>240) return NULL;
    CGVirtualDisplayDescriptor *d=[CGVirtualDisplayDescriptor new];
    d.name=name; d.maxPixelsWide=width; d.maxPixelsHigh=height;
    d.sizeInMillimeters=CGSizeMake(width*25.4/96,height*25.4/96);
    d.redPrimary=CGPointMake(0.64,0.33); d.greenPrimary=CGPointMake(0.3,0.6);
    d.bluePrimary=CGPointMake(0.15,0.06); d.whitePoint=CGPointMake(0.3127,0.3290);
    d.vendorID=0x544b; d.productID=0x200; d.serialNum=serial;
    d.queue=dispatch_get_global_queue(QOS_CLASS_USER_INTERACTIVE,0);
    CGVirtualDisplay *display=[[CGVirtualDisplay alloc] initWithDescriptor:d];
    CGVirtualDisplaySettings *s=[CGVirtualDisplaySettings new]; s.hiDPI=hiDPI?1:0;
    s.modes=@[[[CGVirtualDisplayMode alloc] initWithWidth:width height:height refreshRate:hz]];
    if (!display || ![display applySettings:s]) return NULL;
    return (__bridge_retained void *)display;
}
uint32_t TKDisplayID(void *handle) { return [(__bridge CGVirtualDisplay *)handle displayID]; }
void TKDisplayDestroy(void *handle) { if(handle) { id display=CFBridgingRelease(handle); display=nil; } }
