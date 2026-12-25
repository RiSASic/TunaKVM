#!/usr/bin/env python3
"""Installed Mac smoke test. Creates and removes a temporary 1280 x 720 virtual display."""
import json,subprocess,time
cli='/Applications/TunaKVM.app/Contents/Resources/tunakvm-cli'
def rpc(method,params={}):
 p=subprocess.run([cli,'rpc',method,json.dumps(params)],capture_output=True,timeout=20)
 r=json.loads(p.stdout)
 if 'error' in r:raise RuntimeError(method,str(r['error'])[:140])
 return r['result']
status=rpc('status')
print('listening',status['listening'],'connected count',len(status['peers']))
print('privacy',rpc('permissions.get')['system'])
for name in ['topology','clipboard.status','audio.status','audio.list-devices','capabilities.get','scene.list','display.list','display.probe','display.enumerate']:
 r=rpc(name)
 print(name,'OK',len(r) if isinstance(r,list) else '')
before=rpc('display.enumerate')
assert not any(d['virtual_display'] for d in before)
item=rpc('display.create',dict(spec=dict(width=1280,height=720,refresh_millihz=60000,dpi=96,rotation='landscape')))
try:
 assert item['virtual_display']
 time.sleep(1)
 assert any(d['display_id']==item['display_id'] and d['virtual_display'] for d in rpc('display.enumerate'))
 print('virtual display active')
finally:
 rpc('display.destroy',dict(display_id=item['display_id'],generation=item['generation']))
time.sleep(2)
assert len(rpc('display.enumerate'))==len(before)
print('display cleanup OK')
