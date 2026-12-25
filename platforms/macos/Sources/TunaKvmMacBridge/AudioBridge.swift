import Foundation
import AVFoundation
import ScreenCaptureKit
import CoreAudio
import CoreMedia
// 48 kHz stereo float PCM stays binary across the native boundary.
final class AudioBridge:NSObject,SCStreamOutput,SCStreamDelegate,AVCaptureAudioDataOutputSampleBufferDelegate{
 private var mic: AVCaptureSession?
 private let micQueue = DispatchQueue(label:"TunaKVM.audio.microphone")
 private func startMic() throws {
  guard AVCaptureDevice.authorizationStatus(for:.audio) == .authorized else {
   if AVCaptureDevice.authorizationStatus(for:.audio) == .notDetermined {
    AVCaptureDevice.requestAccess(for:.audio) { _ in }
   }
   throw NSError(domain:"请允许麦克风权限后重新开启共享",code:1)
  }
  guard let device = AVCaptureDevice.default(for:.audio) else {
   throw NSError(domain:"未找到默认麦克风",code:2)
  }
  let session = AVCaptureSession()
  let input = try AVCaptureDeviceInput(device:device)
  let output = AVCaptureAudioDataOutput()
  output.audioSettings = [
   AVFormatIDKey:kAudioFormatLinearPCM, AVSampleRateKey:48000, AVNumberOfChannelsKey:2,
   AVLinearPCMIsFloatKey:true, AVLinearPCMBitDepthKey:32,
   AVLinearPCMIsBigEndianKey:false, AVLinearPCMIsNonInterleaved:false
  ]
  guard session.canAddInput(input) else { throw NSError(domain:"麦克风不可用",code:3) }
  session.addInput(input)
  guard session.canAddOutput(output) else { throw NSError(domain:"PCM 输出不可用",code:4) }
  session.addOutput(output)
  output.setSampleBufferDelegate(self,queue:micQueue)
  session.startRunning()
  guard session.isRunning else { throw NSError(domain:"麦克风启动失败",code:5) }
  mic = session
 }
 func captureOutput(_ output: AVCaptureOutput, didOutput sample: CMSampleBuffer,
                    from connection: AVCaptureConnection) {
  pack(sample)
 }

 var stream:SCStream?;var engine:AVAudioEngine?;var players:[String:AVAudioPlayerNode]=[:]
 let lock=NSLock();var handler:((Data)->Void)?;var captured:UInt64=0;var rendered:UInt64=0;var send=false;var receive=false;var error:String?;var oldMute:(AudioObjectID,UInt32)?
 func defaultOutput()throws->AudioObjectID{var address=AudioObjectPropertyAddress(mSelector:kAudioHardwarePropertyDefaultOutputDevice,mScope:kAudioObjectPropertyScopeGlobal,mElement:kAudioObjectPropertyElementMain);var device=AudioObjectID(0);var size=UInt32(MemoryLayout.size(ofValue:device));let s=AudioObjectGetPropertyData(AudioObjectID(kAudioObjectSystemObject),&address,0,nil,&size,&device);guard s==noErr else{throw NSError(domain:"CoreAudio default device",code:Int(s))};return device}
 func mute(_ device:AudioObjectID,_ value:UInt32?)throws->UInt32{var address=AudioObjectPropertyAddress(mSelector:kAudioDevicePropertyMute,mScope:kAudioDevicePropertyScopeOutput,mElement:kAudioObjectPropertyElementMain);var current:UInt32=0;var size:UInt32=4;let s=AudioObjectGetPropertyData(device,&address,0,nil,&size,&current);guard s==noErr else{throw NSError(domain:"CoreAudio output mute read",code:Int(s))};if var v=value{let s=AudioObjectSetPropertyData(device,&address,0,nil,4,&v);guard s==noErr else{throw NSError(domain:"CoreAudio output mute write",code:Int(s))}};return current}
 func configure(send:Bool,receive:Bool,muteLocal:Bool,microphone:Bool)async throws{
  await stop();self.send=send;self.receive=receive;error=nil
  do {
  if receive{let engine=AVAudioEngine();_ = engine.mainMixerNode;engine.prepare();try engine.start();self.engine=engine}
  if send && microphone {try startMic();return}
  if send{let content=try await SCShareableContent.excludingDesktopWindows(false,onScreenWindowsOnly:true);guard let display=content.displays.first else{throw NSError(domain:"audio capture requires active display",code:1)};let c=SCStreamConfiguration();c.width=2;c.height=2;c.minimumFrameInterval=CMTime(value:1,timescale:1);c.capturesAudio=true;c.excludesCurrentProcessAudio=true;c.sampleRate=48000;c.channelCount=2;let stream=SCStream(filter:SCContentFilter(display:display,excludingWindows:[]),configuration:c,delegate:self);try stream.addStreamOutput(self,type:.audio,sampleHandlerQueue:DispatchQueue(label:"TunaKVM.audio.capture"));try await stream.startCapture();self.stream=stream;if muteLocal{let device=try defaultOutput();let old=try mute(device,1);oldMute=(device,old)}}
  } catch {await stop();self.error=String(describing:error);throw error}
 }
 func stream(_ stream:SCStream,didStopWithError error:Error){self.error=String(describing:error)}
 func stream(_ stream:SCStream,didOutputSampleBuffer sample:CMSampleBuffer,of type:SCStreamOutputType){guard type == .audio, self.stream === stream else{return};pack(sample)}
 func pack(_ sample: CMSampleBuffer){guard send,let description=CMSampleBufferGetFormatDescription(sample),let format=CMAudioFormatDescriptionGetStreamBasicDescription(description)?.pointee,format.mSampleRate==48000,format.mFormatID==kAudioFormatLinearPCM,format.mFormatFlags&kAudioFormatFlagIsFloat != 0 else{return};let n=CMSampleBufferGetNumSamples(sample);var required=0;var block:CMBlockBuffer?;CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(sample,bufferListSizeNeededOut:&required,bufferListOut:nil,bufferListSize:0,blockBufferAllocator:nil,blockBufferMemoryAllocator:nil,flags:0,blockBufferOut:nil);let memory=UnsafeMutableRawPointer.allocate(byteCount:required,alignment:MemoryLayout<AudioBufferList>.alignment);defer{memory.deallocate()};let list=memory.bindMemory(to:AudioBufferList.self,capacity:1);guard CMSampleBufferGetAudioBufferListWithRetainedBlockBuffer(sample,bufferListSizeNeededOut:nil,bufferListOut:list,bufferListSize:required,blockBufferAllocator:nil,blockBufferMemoryAllocator:nil,flags:0,blockBufferOut:&block)==noErr else{return};let buffers=UnsafeMutableAudioBufferListPointer(list);guard !buffers.isEmpty else{return};let planar=format.mFormatFlags&kAudioFormatFlagIsNonInterleaved != 0;var packed=[Float](repeating:0,count:n*2);for i in 0..<n{for ch in 0..<2{let index=planar ? min(ch,buffers.count-1):0;guard let p=buffers[index].mData?.assumingMemoryBound(to:Float.self) else{return};packed[i*2+ch]=p[planar ? i:i*Int(format.mChannelsPerFrame)+min(ch,Int(format.mChannelsPerFrame)-1)]}};captured+=UInt64(n);handler?(packed.withUnsafeBytes{Data($0)})}
 func play(peer:String,bytes:Data,gain:Float)throws{guard receive,let engine=engine else{return};guard bytes.count%8==0,bytes.count<=23040,let format=AVAudioFormat(standardFormatWithSampleRate:48000,channels:2),let buffer=AVAudioPCMBuffer(pcmFormat:format,frameCapacity:AVAudioFrameCount(bytes.count/8)) else{throw NSError(domain:"invalid audio PCM",code:1)};buffer.frameLength=buffer.frameCapacity;bytes.withUnsafeBytes{p in let floats=p.bindMemory(to:Float.self);for i in 0..<Int(buffer.frameLength){buffer.floatChannelData![0][i]=floats[i*2];buffer.floatChannelData![1][i]=floats[i*2+1]}};lock.lock();defer{lock.unlock()};if !engine.isRunning{try engine.start()};let player:AVAudioPlayerNode;if let current=players[peer]{player=current}else{player=AVAudioPlayerNode();engine.attach(player);engine.connect(player,to:engine.mainMixerNode,format:format);players[peer]=player;player.play()};player.volume=gain;player.scheduleBuffer(buffer);rendered+=UInt64(buffer.frameLength)}
 private func stopPlayback(){lock.lock();for p in players.values{p.stop()};players.removeAll();engine?.stop();engine=nil;lock.unlock()}
 func stop()async{if let mic=mic{mic.stopRunning();micQueue.sync{};self.mic=nil};if let stream=stream{try? await stream.stopCapture()};stream=nil;stopPlayback();if let(device,value)=oldMute{_ = try? mute(device,value)};oldMute=nil;send=false;receive=false}
 func status()->[String:Any]{return ["send_enabled":send,"receive_enabled":receive,"mute_local_on_send":oldMute != nil,"capture_active":stream != nil || mic != nil,"captured_frames":captured,"rendered_frames":rendered,"last_error":error ?? "","loopback_excludes_self":true,"settings":["route":receive ? "mix":"local","capture":send,"microphone":mic != nil,"mute_local":oldMute != nil,"send_enabled":send,"receive_enabled":receive,"mute_local_on_send":oldMute != nil,"codec":"pcm","peers":[:]]]}
}
