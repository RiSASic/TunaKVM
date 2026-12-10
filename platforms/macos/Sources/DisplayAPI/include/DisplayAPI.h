#import <Foundation/Foundation.h>
#import <CoreGraphics/CoreGraphics.h>
// Private CoreGraphics ABI is isolated to this target and its disposable executable.
void *TKDisplayCreate(NSString *name, uint32_t width, uint32_t height, double hz, bool hiDPI, uint32_t serial);
uint32_t TKDisplayID(void *handle);
void TKDisplayDestroy(void *handle);
