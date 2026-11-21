#!/usr/bin/env python3
"""Exercise Chromium tab sharing on an owned display, profile and loopback site.

Run with the toolchain's Python. Results go to stdout; --artifact can retain that
output through builder. No accounts, real profiles or host media devices are used.
"""
import argparse
import asyncio
import base64
import http.server
import json
import os
from pathlib import Path
import signal
import tempfile
import threading
import time
from urllib.parse import unquote

SCROLL_PAGE = b'''<!doctype html><title>Scroll fixture</title><style>
body {margin:0;height:100000px;background:repeating-linear-gradient(
0deg,#fff 0px,#fff 30px,#222 30px,#222 60px)}
</style><script>
addEventListener('scroll',()=>fetch('/scroll?'+JSON.stringify({
 time:performance.timeOrigin+performance.now(),y:scrollY})),{passive:true});
</script>'''

PAGE = b'''<!doctype html><title>Kanto fixture</title><style>
body {margin:0;background:rgb(200,0,0)} canvas {position:absolute;left:0;top:100px}
</style><input id="text" style="width:300px;height:50px"><canvas width="1200" height="650"></canvas>
<script>
fetch('/webdriver?' + navigator.webdriver);
if(location.pathname === '/blue') document.body.style.background='rgb(0,0,200)';
const c=document.querySelector('canvas').getContext('2d'); let n=0;
function draw(){ c.clearRect(0,0,1200,650); c.fillStyle='white'; c.fillText('Managed Chromium tab',50,50);
c.fillStyle='lime'; c.fillRect((n++*5)%1100,100,80,80); requestAnimationFrame(draw); } draw();
const audio=new AudioContext(), tone=audio.createOscillator(); tone.connect(audio.destination); tone.start();
</script>'''


class Site(http.server.BaseHTTPRequestHandler):
    media = b''
    playback = []
    webdriver = None
    scrolls = []

    def do_GET(self):
        data, mime = PAGE, 'text/html'
        if self.path == '/scroll':
            data = SCROLL_PAGE
        elif self.path.startswith('/scroll?'):
            self.scrolls.append(json.loads(unquote(self.path.split('?', 1)[1])))
            data = b''
        elif self.path == '/clip.webm':
            data, mime = self.media, 'video/webm'
        elif self.path == '/playback':
            data = b'''<!doctype html><video autoplay src="/clip.webm"></video><script>
const v=document.querySelector('video');
setInterval(()=>{if(!v.paused && v.readyState>=2) fetch('/clock?'+v.currentTime)},100);
</script>'''
        elif self.path.startswith('/webdriver?'):
            Site.webdriver = json.loads(self.path.split('?', 1)[1])
            data = b''
        elif self.path.startswith('/clock?'):
            self.playback.append(float(self.path.split('?', 1)[1]))
            data = b''
        self.send_response(200)
        self.send_header('Content-Type', mime)
        self.send_header('Content-Length', str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, *_):
        pass


async def probe(toolchain, root, pipelined=False, low_delay=False):
    from playwright.async_api import async_playwright
    runtime = root / 'wayland'
    runtime.mkdir(mode=0o700)
    # Persistent data paths may be long or contain spaces; sockets must not use them.
    root = root / ('browser data ' + 'x' * 100)
    root.mkdir(mode=0o700)
    for name in ['home', 'chromium', 'downloads', 'screenshots']:
        (root / name).mkdir(mode=0o700)
    (runtime / 'alsa.conf').write_text('pcm.!default { type null }\n')
    (runtime / 'daemon.conf').write_text(
        'daemonize = no\nsystem-instance = no\nuse-pid-file = no\nexit-idle-time = -1\nfail = yes\n')
    (runtime / 'client.conf').write_text(
        'autospawn = no\ndefault-server = unix:' + str(runtime / 'native') + '\n')
    environment = dict(PATH=os.environ.get('PATH', ''), LANG='C.UTF-8', HOME=str(root / 'home'),
                       XDG_RUNTIME_DIR=str(runtime), PULSE_SINK='browser',
                       ALSA_CONFIG_PATH=str(runtime / 'alsa.conf'),
                       PULSE_CLIENTCONFIG=str(runtime / 'client.conf'),
                       PULSE_SERVER='unix:' + str(runtime / 'native'), PIPEWIRE_REMOTE='kanto-no-host-audio',
                       JACK_NO_START_SERVER='1', JACK_DEFAULT_SERVER='kanto-no-host-audio')
    gpu = any(Path('/dev/dri').glob('renderD*'))
    environment.update(WLR_BACKENDS='headless', WLR_LIBINPUT_NO_DEVICES='1',
                       WLR_RENDERER='gles2' if gpu else 'pixman')
    pulse = helper = reader = None
    pending, frames = {}, []
    number = 0

    async def read():
        while line := await helper.stdout.readline():
            item = json.loads(line)
            if item.get('event') == 'frame':
                frames.append((item['width'], item['height']))
            if item.get('id') in pending:
                pending.pop(item['id']).set_result(item)

    async def call(op, **arguments):
        nonlocal number
        number += 1
        future = asyncio.get_running_loop().create_future()
        pending[number] = future
        helper.stdin.write((json.dumps(dict(arguments, id=number, op=op)) + '\n').encode())
        await helper.stdin.drain()
        item = await asyncio.wait_for(future, 120)
        assert item.get('ok'), item
        return item['result']

    site = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    address = f'http://127.0.0.1:{site.server_port}'
    try:
        pulse_environment = dict(HOME=str(runtime), XDG_RUNTIME_DIR=str(runtime),
            PULSE_RUNTIME_PATH=str(runtime), PULSE_STATE_PATH=str(runtime), PULSE_CONFIG_PATH=str(runtime),
            PULSE_CONFIG=str(runtime / 'daemon.conf'),
            PULSE_CLIENTCONFIG=str(runtime / 'client.conf'))
        pulse = await asyncio.create_subprocess_exec(str(toolchain / 'bin/pulseaudio'),
            '--daemonize=no', '--system=no', '--use-pid-file=no', '--exit-idle-time=-1', '--fail=yes', '-n',
            '--load=module-null-sink sink_name=browser rate=48000 channels=2',
            '--load=module-native-protocol-unix socket=' + str(runtime / 'native') + ' auth-anonymous=1',
            env=pulse_environment, cwd=runtime, stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.DEVNULL, start_new_session=True)
        for _ in range(100):
            assert pulse.returncode is None, 'Private audio server stopped'
            if (runtime / 'native').is_socket():
                break
            await asyncio.sleep(.05)
        assert (runtime / 'native').is_socket(), 'Private audio readiness timeout'
        helper = await asyncio.create_subprocess_exec(str(toolchain / 'bin/cage'), '--',
            str(toolchain / 'python/bin/python3.11'), '-I',
            str(toolchain / 'share/kanto-browser/kanto_browser_helper.py'), env=environment,
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, start_new_session=True)
        reader = asyncio.create_task(read())
        preferences = root / 'chromium' / 'Default' / 'Preferences'
        preferences.parent.mkdir()
        preferences.write_text(json.dumps({'session': {'restore_on_startup': 4, 'startup_urls': [address + '/old']},
                                          'profile': {'exit_type': 'Crashed', 'exited_cleanly': False}}))
        await call('start', profile_dir=str(root / 'chromium'), downloads_dir=str(root / 'downloads'),
                   screenshots_dir=str(root / 'screenshots'), executable_path=str(toolchain / 'bin/chromium'),
                   extension_dir=str(toolchain / 'share/kanto-browser/extension'))
        initial = await call('tabs')
        assert len(initial['tabs']) == 1 and initial['tabs'][0]['url'] == 'about:blank', initial
        await call('navigate', url=address)
        for _ in range(100):
            if Site.webdriver is not None:
                break
            await asyncio.sleep(.05)
        assert Site.webdriver is False, f'Managed navigator.webdriver: {Site.webdriver}'
        await call('resize', width=1280, height=800, device_scale_factor=2)
        # The picture fallback runs until a WebRTC viewer connects, so see one picture first.
        for _ in range(150):
            if frames:
                break
            await asyncio.sleep(.1)
        assert frames, 'Picture fallback is missing'
        environment['WAYLAND_DISPLAY'] = str(next(path for path in runtime.glob('wayland-*')
                                                   if path.is_socket()))
        async with async_playwright() as pw:
            viewer = await pw.chromium.launch(executable_path=str(toolchain / 'bin/chromium'), headless=False,
                env=environment, args=['--ozone-platform=wayland', '--autoplay-policy=no-user-gesture-required',
                                       '--disable-features=WebRtcHideLocalIpsWithMdns'])
            page = await viewer.new_page()
            await page.goto(address)
            offer = await page.evaluate('''async () => {
              window.makeOffer = async () => {
                window.pc = new RTCPeerConnection(); window.video = document.createElement('video');
                video.autoplay = true; document.body.append(video);
                window.stream = new MediaStream(); video.srcObject = stream;
                for (const kind of ['video','audio']) {
                    const t = pc.addTransceiver(kind, {direction:'recvonly'});
                    stream.addTrack(t.receiver.track);
                }
                await pc.setLocalDescription(await pc.createOffer());
                if(pc.iceGatheringState !== 'complete') await new Promise(resolve => pc.onicegatheringstatechange=()=>{
                    if(pc.iceGatheringState==='complete') resolve(); });
                return pc.localDescription.sdp;
              };
              return await makeOffer();
            }''')
            if low_delay:
                await page.evaluate('''() => { for(const r of pc.getReceivers()) {
                    if('jitterBufferTarget' in r) r.jitterBufferTarget=0;
                    if('playoutDelayHint' in r) r.playoutDelayHint=0;
                }}''')
            answer = await call('media', offer=offer, viewer='probe')
            await page.evaluate("sdp => pc.setRemoteDescription({type:'answer',sdp})", answer['answer'])
            await page.wait_for_function('video.videoWidth > 0', timeout=20000)
            async def stats():
                return await page.evaluate('''async () => {
                    const reports = [...(await pc.getStats()).values()];
                    const v = reports.find(r=>r.type==='inbound-rtp' && r.kind==='video');
                    const a = reports.find(r=>r.type==='inbound-rtp' && r.kind==='audio');
                    return {frames:v?.framesDecoded||0, time:performance.now(),
                        size:[video.videoWidth,video.videoHeight], audio:!!a, audioBytes:a?.bytesReceived||0, audioEnergy:a?.totalAudioEnergy||0,
                        received:v?.framesReceived, decodeTime:v?.totalDecodeTime, dropped:v?.framesDropped,
                        codec:reports.find(r=>r.id===v?.codecId)?.mimeType,
                        codec_parameters:reports.find(r=>r.id===v?.codecId)?.sdpFmtpLine};
                }''')
            await asyncio.sleep(2)
            before = await stats()
            await asyncio.sleep(5)
            after = await stats()
            fps = (after['frames'] - before['frames']) * 1000 / (after['time'] - before['time'])
            assert after['size'] == [2560, 1600], after
            assert after['audio'] and after['audioBytes'] > 0, after
            assert after['audioEnergy'] > 0, f'Tab audio is silent: {after}'
            await call('input', event={'kind':'button','x':.05,'y':.025,'button':0,'down':True})
            await call('input', event={'kind':'button','x':.05,'y':.025,'button':0,'down':False})
            for char in 'hé!':
                await call('input', event={'kind':'key','code':'KeyH','key':char,'down':True})
                await call('input', event={'kind':'key','code':'KeyH','key':char,'down':False})
            assert 'hé!' in (await call('snapshot'))['text']
            async def pixel():
                return await page.evaluate('''() => { const c=document.createElement('canvas'); c.width=c.height=1;
                    const ctx=c.getContext('2d'); ctx.drawImage(video,-2000,-20); return [...ctx.getImageData(0,0,1,1).data]; }''')
            red = await pixel()
            tabs = await call('new_tab', url=address + '/blue')
            assert tabs['created_tab'] != initial['tabs'][0]['id'], tabs
            await asyncio.sleep(.5)
            still_red = await pixel()
            assert still_red[0] > still_red[2] + 100, ('Runtime focus changed pinned video', still_red)
            await page.evaluate('() => { window.redVideo=video; window.redPc=pc; }')
            blue_offer = await page.evaluate('makeOffer()')
            blue_answer = await call('media', offer=blue_offer, viewer='probe-blue', tab=tabs['created_tab'])
            await page.evaluate("sdp => pc.setRemoteDescription({type:'answer',sdp})", blue_answer['answer'])
            await page.wait_for_function('video.videoWidth > 0', timeout=20000)
            for _ in range(100):
                blue = await pixel()
                if blue[2] > blue[0] + 100:
                    break
                await asyncio.sleep(.1)
            assert red[0] > red[2] + 100 and blue[2] > blue[0] + 100, (red, blue)
            await call('select_tab', tab=tabs['tabs'][0]['id'])
            await asyncio.sleep(.5)
            still_blue = await pixel()
            assert still_blue[2] > still_blue[0] + 100, ('Runtime focus changed pinned video', still_blue)
            red_again = await page.evaluate('''() => { const c=document.createElement('canvas'); c.width=c.height=1;
                const ctx=c.getContext('2d'); ctx.drawImage(redVideo,-2000,-20); return [...ctx.getImageData(0,0,1,1).data]; }''')
            assert red_again[0] > red_again[2] + 100, red_again
            await call('media_close', viewer='probe-blue')
            await call('navigate', url=address + '/scroll')
            await asyncio.sleep(2)
            await page.evaluate('''() => {
                window.changed=[]; window.reference=null;
                const c=document.createElement('canvas'); c.width=c.height=32;
                const ctx=c.getContext('2d',{willReadFrequently:true});
                function frame() {
                    ctx.drawImage(video,0,0,64,64,0,0,32,32);
                    const pixels=ctx.getImageData(0,0,32,32).data;
                    if(reference) {
                        let diff=0;
                        for(let i=0;i<pixels.length;i+=4) diff+=Math.abs(pixels[i]-reference[i]);
                        if(diff>10000) changed.push(Date.now());
                    }
                    reference=new Uint8ClampedArray(pixels);
                    video.requestVideoFrameCallback(frame);
                }
                video.requestVideoFrameCallback(frame);
            }''')
            Site.scrolls = []
            scroll_before = await stats()
            sent = time.time() * 1000
            started = time.monotonic()
            events = 0
            # Alternating wheel and move exposes the old serial renderer round trip.
            while time.monotonic() - started < 3:
                for event in [dict(kind='wheel', x=.5, y=.5, dx=0, dy=13),
                              dict(kind='move', x=.5, y=.5)]:
                    if pipelined:
                        helper.stdin.write((json.dumps(dict(op='input', viewer='scroll', event=event))+'\n').encode())
                        await helper.stdin.drain()
                    else:
                        await call('input', viewer='scroll', event=event)
                events += 1
                await asyncio.sleep(max(0, started + events / 120 - time.monotonic()))
            scroll_after = await stats()
            await asyncio.sleep(2)
            still = await stats()
            changed = await page.evaluate('changed')
            assert Site.scrolls and changed, 'Wheel did not change the page and received video'
            scroll_fps = (scroll_after['frames']-scroll_before['frames'])*1000/(scroll_after['time']-scroll_before['time'])
            assert still['size'] == scroll_before['size'], (scroll_before, still)
            print(json.dumps(dict(scroll_input_to_page_ms=round(Site.scrolls[0]['time']-sent, 1),
                scroll_input_to_frame_ms=round(changed[0]-sent, 1),
                scroll_fps=round(scroll_fps, 1), wheel_events=events,
                scroll_distance=Site.scrolls[-1]['y'], scroll_updates=len(Site.scrolls),
                scroll_dropped=scroll_after['dropped']-scroll_before['dropped'],
                still_size=still['size'], gpu_available=gpu)), flush=True)
            await call('input', viewer='scroll', event={'kind':'release'})
            await call('media_close', viewer='probe')
            # Generate a local video with an audio track; no external site or encoder needed.
            encoded = await page.evaluate('''async () => {
                const canvas=document.createElement('canvas'); canvas.width=160; canvas.height=90;
                const audio=new AudioContext(), tone=audio.createOscillator();
                const destination=audio.createMediaStreamDestination();
                tone.connect(destination); tone.start(); await audio.resume();
                const stream=canvas.captureStream(10);
                stream.addTrack(destination.stream.getAudioTracks()[0]);
                const recorder=new MediaRecorder(stream, {mimeType:'video/webm'}), chunks=[];
                recorder.ondataavailable=e=>chunks.push(e.data);
                const stopped=new Promise(resolve=>recorder.onstop=resolve);
                recorder.start();
                const timer=setInterval(()=>canvas.getContext('2d').fillRect(0,0,160,90),100);
                await new Promise(resolve=>setTimeout(resolve,3000)); recorder.stop(); await stopped;
                clearInterval(timer); tone.stop(); stream.getTracks().forEach(t=>t.stop()); await audio.close();
                return await new Promise(resolve=>{const reader=new FileReader();
                    reader.onload=()=>resolve(reader.result.split(',')[1]);
                    reader.readAsDataURL(new Blob(chunks, {type:'video/webm'}));});
            }''')
            Site.media = base64.b64decode(encoded, validate=True)
            Site.playback = []
            await call('navigate', url=address + '/playback')
            for _ in range(100):
                if Site.playback and max(Site.playback) - min(Site.playback) > 1:
                    break
                await asyncio.sleep(.05)
            advance = max(Site.playback, default=0) - min(Site.playback, default=0)
            assert advance > 1, f'Video playback clock stalled: {Site.playback}'
            assert pulse.returncode is None, 'Private audio server stopped'
            await viewer.close()
            print(json.dumps(dict(fps=round(fps, 1), codec=after.get('codec'),
                codec_parameters=after.get('codec_parameters'), size=after['size'], audio_track=after['audio'],
                audio_energy=after['audioEnergy'], video_time_advance=round(advance, 2),
                cdp_input=True, pinned_tabs=True, no_restore=True, fallback_frames=len(frames), private_pulse=True)), flush=True)
            if gpu:
                assert fps >= 50, f'Only {fps:.1f} fps: {after}'
        await call('close')
        await asyncio.wait_for(helper.wait(), 10)
        assert helper.returncode == 0
    finally:
        site.shutdown()
        if reader is not None:
            reader.cancel()
        for process in [helper, pulse]:
            if process is None:
                continue
            try: os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError: pass
            try: await asyncio.wait_for(process.wait(), 5)
            except asyncio.TimeoutError: pass
            finally:
                try: os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError: pass
                await process.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('toolchain', type=Path)
    parser.add_argument('--pipelined', action='store_true')
    parser.add_argument('--low-delay', action='store_true')
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix='kb-') as temporary:
        asyncio.run(probe(args.toolchain.resolve(strict=True), Path(temporary), args.pipelined, args.low_delay))


if __name__ == '__main__':
    main()
