import Foundation
import AppKit
import AVFoundation
import ScreenCaptureKit
import VideoToolbox
import CoreMedia
import IOKit.pwr_mgt
import ApplicationServices
let args=CommandLine.arguments
func option(_ key:String)->String?{guard let i=args.firstIndex(of:key),i+1<args.count else{return nil};return args[i+1]}
func output(_ value:[String:Any]){if let data=try? JSONSerialization.data(withJSONObject:value,options:[.sortedKeys]),let line=String(data:data,encoding:.utf8){print(line);if let path=option("--report"){try? data.write(to:URL(fileURLWithPath:path),options:.atomic)}}}
if let pane = option("--request-pane") {
    let app = NSApplication.shared
    app.setActivationPolicy(.accessory)
    switch pane {
    case "accessibility":
        let options = [kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String: true] as CFDictionary
        _ = AXIsProcessTrustedWithOptions(options)
        RunLoop.main.run(until: Date().addingTimeInterval(1.5))
    case "input_monitoring":
        _ = CGRequestListenEventAccess()
        RunLoop.main.run(until: Date().addingTimeInterval(1.5))
    case "screen_recording":
        _ = CGRequestScreenCaptureAccess()
        RunLoop.main.run(until: Date().addingTimeInterval(1.5))
    case "microphone":
        let status = AVCaptureDevice.authorizationStatus(for: .audio)
        if status == .denied || status == .restricted {
            exit(10)
        }
        if status == .notDetermined {
            app.activate(ignoringOtherApps: true)
            let sem = DispatchSemaphore(value: 0)
            AVCaptureDevice.requestAccess(for: .audio) { _ in sem.signal() }
            let deadline = Date().addingTimeInterval(90)
            while sem.wait(timeout: .now()) == .timedOut && Date() < deadline {
                RunLoop.main.run(mode: .default, before: Date().addingTimeInterval(0.1))
            }
        }
    default: exit(2)
    }
    exit(0)
}
if args.contains("--request-permissions") {
    let app=NSApplication.shared
    app.setActivationPolicy(.regular)
    app.activate(ignoringOtherApps:true)
    let screen=CGRequestScreenCaptureAccess()
    let options=[kAXTrustedCheckOptionPrompt.takeUnretainedValue() as String:true] as CFDictionary
    let accessibility=AXIsProcessTrustedWithOptions(options)
    let input=CGRequestListenEventAccess()
    output(["requested":true,"screen_recording":screen,"accessibility":accessibility,"input_monitoring":input])
    // Leave time for Settings to attribute the request to the application bundle.
    RunLoop.current.run(until:Date().addingTimeInterval(10))
    exit(0)
}
let permissions:[String:Bool]=["screen_recording":CGPreflightScreenCaptureAccess(),"accessibility":AXIsProcessTrusted(),"input_monitoring":CGPreflightListenEventAccess(),"microphone":AVCaptureDevice.authorizationStatus(for:.audio) == .authorized]
if args.contains("--probe") {output(["permissions":permissions,"pid":ProcessInfo.processInfo.processIdentifier,"platform":"macos","auto_exit_secs":option("--auto-exit-secs") ?? "60"]);exit(0)}
if args.contains("--serve") {
    let app=NSApplication.shared;app.setActivationPolicy(.accessory)
    guard let path=option("--socket"),let seconds=Double(option("--auto-exit-secs") ?? "86400"),seconds>0,seconds<=86400 else{fatalError("invalid server arguments")}
    let owner = option("--owner-pid").flatMap(Int32.init) ?? 0
    let followOwner = args.contains("--follow-owner") && owner > 1
    let server = NativeServer(path: path, seconds: followOwner ? nil : seconds, owner: owner)
    do {try server.serve();app.run()}catch{output(["error":String(describing:error)]);exit(1)}
    exit(0)
}
guard let seconds=Double(option("--auto-exit-secs") ?? "60"),seconds>0,seconds<=3600 else{fatalError("invalid bounded lifetime")}
guard permissions["screen_recording"]==true else {output(["error":"screen_recording permission missing","permissions":permissions]);exit(2)}
final class Capture:NSObject,SCStreamOutput,SCStreamDelegate {
    var stream:SCStream?;var encoder:VTCompressionSession?;var assertion:IOPMAssertionID=0
    var frames=0;var encoded=0;var bytes=0;var lastError:String?;var hardware=false
    let queue=DispatchQueue(label:"TunaKVM.capture",qos:.userInteractive)
    let outputFile:FileHandle?
    var unitHandler:((Data,Int64)->Void)?
    var keepAwake=false
    var systemAssertion:IOPMAssertionID=0
    var powerError:IOReturn=0
    let codec:CMVideoCodecType
    init(path:String,codec:CMVideoCodecType)throws{
        self.codec=codec
        if path=="-"{outputFile=nil}else{guard FileManager.default.createFile(atPath:path,contents:nil) else{throw NSError(domain:"output create failed",code:1)};outputFile=try FileHandle(forWritingTo:URL(fileURLWithPath:path))};super.init()
    }
    func setupEncoder(width:Int32,height:Int32)throws {
        let spec:[CFString:Any]=[kVTVideoEncoderSpecification_RequireHardwareAcceleratedVideoEncoder:true]
        let code=VTCompressionSessionCreate(allocator:kCFAllocatorDefault,width:width,height:height,codecType:codec,encoderSpecification:spec as CFDictionary,imageBufferAttributes:nil,compressedDataAllocator:nil,outputCallback:{ref,_,status,_,sample in
            guard let ref=ref else{return};let me=Unmanaged<Capture>.fromOpaque(ref).takeUnretainedValue()
            guard status==noErr,let sample=sample,CMSampleBufferDataIsReady(sample) else{me.lastError="encode status \(status)";return}
            do {try me.write(sample)} catch{me.lastError=String(describing:error)}
        },refcon:Unmanaged.passUnretained(self).toOpaque(),compressionSessionOut:&encoder)
        guard code==noErr,let session=encoder else{throw NSError(domain:"hardware encoder create",code:Int(code))}
        for (key,value) in [(kVTCompressionPropertyKey_RealTime,kCFBooleanTrue!),(kVTCompressionPropertyKey_AllowFrameReordering,kCFBooleanFalse!)] {
            let status=VTSessionSetProperty(session,key:key,value:value);guard status==noErr else{throw NSError(domain:"encoder property",code:Int(status))}
        }
        let properties:[CFString:Any]=[kVTCompressionPropertyKey_AverageBitRate:12_000_000,kVTCompressionPropertyKey_ExpectedFrameRate:60,kVTCompressionPropertyKey_MaxKeyFrameInterval:1]
        let configured=VTSessionSetProperties(session,propertyDictionary:properties as CFDictionary)
        guard configured==noErr else{throw NSError(domain:"encoder settings",code:Int(configured))}
        var enabled:CFTypeRef?;VTSessionCopyProperty(session,key:kVTCompressionPropertyKey_UsingHardwareAcceleratedVideoEncoder,allocator:kCFAllocatorDefault,valueOut:&enabled)
        hardware=(enabled as? Bool)==true
        let ready=VTCompressionSessionPrepareToEncodeFrames(session);guard ready==noErr else{throw NSError(domain:"encoder prepare",code:Int(ready))}
    }
    func write(_ sample:CMSampleBuffer)throws {
        guard let block=CMSampleBufferGetDataBuffer(sample),let format=CMSampleBufferGetFormatDescription(sample) else{return}
        // Emit Annex B including fresh configuration at every key frame.
        let attachments=CMSampleBufferGetSampleAttachmentsArray(sample,createIfNecessary:false) as? [[CFString:Any]]
        let keyframe=(attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool) != true
        let prefix=Data([0,0,0,1]);var unit=Data()
        if keyframe {
            var count=0;var length:Int32=0
            if codec==kCMVideoCodecType_HEVC {
                CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(format,parameterSetIndex:0,parameterSetPointerOut:nil,parameterSetSizeOut:nil,parameterSetCountOut:&count,nalUnitHeaderLengthOut:&length)
            } else {CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format,parameterSetIndex:0,parameterSetPointerOut:nil,parameterSetSizeOut:nil,parameterSetCountOut:&count,nalUnitHeaderLengthOut:&length)}
            for index in 0..<count {
                var pointer:UnsafePointer<UInt8>?;var size=0
                let result:OSStatus
                if codec==kCMVideoCodecType_HEVC {result=CMVideoFormatDescriptionGetHEVCParameterSetAtIndex(format,parameterSetIndex:index,parameterSetPointerOut:&pointer,parameterSetSizeOut:&size,parameterSetCountOut:nil,nalUnitHeaderLengthOut:nil)}
                else {result=CMVideoFormatDescriptionGetH264ParameterSetAtIndex(format,parameterSetIndex:index,parameterSetPointerOut:&pointer,parameterSetSizeOut:&size,parameterSetCountOut:nil,nalUnitHeaderLengthOut:nil)}
                if result==noErr,let p=pointer{unit.append(prefix);unit.append(Data(bytes:p,count:size));bytes+=4+size}
            }
        }
        let size=CMBlockBufferGetDataLength(block);var buffer=Data(count:size)
        let copied=buffer.withUnsafeMutableBytes{CMBlockBufferCopyDataBytes(block,atOffset:0,dataLength:size,destination:$0.baseAddress!)}
        guard copied==noErr else{throw NSError(domain:"block copy",code:Int(copied))}
        var offset=0
        while offset+4<=size {
            let n=buffer[offset..<offset+4].reduce(0){($0<<8)|Int($1)};offset+=4
            guard n>0,offset+n<=size else{throw NSError(domain:"invalid NAL length",code:2)}
            unit.append(prefix);unit.append(buffer[offset..<offset+n]);bytes+=n+4;offset+=n
        }
        if let handler=unitHandler{handler(unit,CMTimeConvertScale(CMSampleBufferGetPresentationTimeStamp(sample),timescale:10_000_000,method:.default).value)}else{try outputFile?.write(contentsOf:unit)}
        encoded+=1
    }
    func stream(_ stream:SCStream,didOutputSampleBuffer sampleBuffer:CMSampleBuffer,of type:SCStreamOutputType){
        guard type == .screen, let image=CMSampleBufferGetImageBuffer(sampleBuffer),let encoder=encoder else{return}
        frames+=1
        let properties:[CFString:Any]=[kVTEncodeFrameOptionKey_ForceKeyFrame:frames==1]
        let result=VTCompressionSessionEncodeFrame(encoder,imageBuffer:image,presentationTimeStamp:CMSampleBufferGetPresentationTimeStamp(sampleBuffer),duration:CMTime(value:1,timescale:60),frameProperties:properties as CFDictionary,sourceFrameRefcon:nil,infoFlagsOut:nil)
        if result != noErr {lastError="encode frame \(result)"}
    }
    func stream(_ stream:SCStream,didStopWithError error:Error){lastError=String(describing:error)}
    func start(displayID:CGDirectDisplayID?)async throws {
        let content=try await SCShareableContent.excludingDesktopWindows(false,onScreenWindowsOnly:true)
        guard let display=content.displays.first(where:{displayID==nil || $0.displayID==displayID}) else{throw NSError(domain:"display not found",code:3)}
        try setupEncoder(width:Int32(display.width),height:Int32(display.height))
        let config=SCStreamConfiguration();config.width=display.width;config.height=display.height
        config.pixelFormat=kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange;config.minimumFrameInterval=CMTime(value:1,timescale:60);config.queueDepth=3
        let filter=SCContentFilter(display:display,excludingWindows:[])
        stream=SCStream(filter:filter,configuration:config,delegate:self);try stream?.addStreamOutput(self,type:.screen,sampleHandlerQueue:queue)
        if keepAwake || args.contains("--prevent-sleep") {
            let result=IOPMAssertionCreateWithName(kIOPMAssertionTypePreventUserIdleSystemSleep as CFString,IOPMAssertionLevel(kIOPMAssertionLevelOn),"TunaKVM bounded remote session" as CFString,&assertion)
            guard result==kIOReturnSuccess else{throw NSError(domain:"power assertion",code:Int(result))}
            powerError=IOPMAssertionCreateWithName("PreventSystemSleep" as CFString,IOPMAssertionLevel(kIOPMAssertionLevelOn),"TunaKVM takeover" as CFString,&systemAssertion)
        }
        try await stream?.startCapture()
    }
    func stop()async {
        try? await stream?.stopCapture()
        queue.sync{if let e=encoder{VTCompressionSessionCompleteFrames(e,untilPresentationTimeStamp:.invalid);VTCompressionSessionInvalidate(e)};encoder=nil}
        if assertion != 0{IOPMAssertionRelease(assertion);assertion=0};if systemAssertion != 0{IOPMAssertionRelease(systemAssertion);systemAssertion=0};try? outputFile?.close()
        output(["frames":frames,"encoded_frames":encoded,"encoded_bytes":bytes,"hardware_encoding":hardware,"codec":codec==kCMVideoCodecType_HEVC ? "hevc":"h264","error":lastError ?? NSNull()])
    }
}
Task {
    do {
        let capture=try Capture(path:option("--output") ?? "/tmp/tunakvm-capture.h264",codec:args.contains("--hevc") ? kCMVideoCodecType_HEVC:kCMVideoCodecType_H264)
        try await capture.start(displayID:option("--display-id").flatMap(UInt32.init))
        try await Task.sleep(nanoseconds:UInt64(seconds*1_000_000_000));await capture.stop();exit(capture.encoded>0 ? 0:3)
    } catch{output(["error":String(describing:error),"permissions":permissions]);exit(1)}
}
dispatchMain()
