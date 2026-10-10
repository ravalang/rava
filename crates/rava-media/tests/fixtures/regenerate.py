#!/usr/bin/env python3
"""Synthetic integer PCM only. FFmpeg is a fixture-generation tool, never runtime."""
import pathlib,wave,struct,subprocess,hashlib,json
root=pathlib.Path(__file__).resolve().parent
# 4096 exactly specified samples at 16000Hz. An integer triangle avoids libm variation.
def wav(name,frames,silent=False):
 with wave.open(str(root/name),'wb') as w:
  w.setnchannels(1);w.setsampwidth(2);w.setframerate(16000)
  w.writeframes(b''.join(struct.pack('<h',0 if silent else ((i%64)-32)*512) for i in range(frames)))
wav('tone.wav',4096);wav('silence.wav',256,True);wav('zero.wav',0)
recipes=[]
for name,args in [('tone.flac',['-c:a','flac']),('tone.mp3',['-c:a','libmp3lame','-b:a','64k']),('tone.m4a',['-c:a','aac','-profile:a','aac_low','-b:a','64k'])]:
 cmd=['ffmpeg','-hide_banner','-loglevel','error','-y','-i',str(root/'tone.wav'),'-map_metadata','-1','-fflags','+bitexact','-flags:a','+bitexact']+args+[str(root/name)]
 subprocess.run(cmd,check=True);recipes.append({'output':name,'arguments':[x.replace(str(root)+'/','') for x in cmd[1:]]})
files=[{'file':p.name,'bytes':p.stat().st_size,'sha256':hashlib.sha256(p.read_bytes()).hexdigest()} for p in sorted(root.iterdir()) if p.suffix in ['.wav','.flac','.mp3','.m4a']]
(root/'metadata.json').write_text(json.dumps({'origin':'synthetic integer triangle; no recording','lossless_frames':4096,'sample_rate':16000,'channels':1,'ffmpeg':subprocess.check_output(['ffmpeg','-version'],text=True).splitlines()[0],'recipes':recipes,'files':files},indent=2)+'\n')
