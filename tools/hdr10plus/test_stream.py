"""Pure CPU tests. Run with python -m unittest discover -s tools/hdr10plus -p test_stream.py."""
import io, math, re, unittest, zlib
from fractions import Fraction
from unittest import mock
import numpy as np
import stream

class Hdr10PlusTests(unittest.TestCase):
    def solid(self,r,g,b):return bytes((r,g,b,255))*64*64
    def test_stats_black_white_and_color(self):
        self.assertEqual(stream.measure(self.solid(0,0,0),64,64),stream.Stats((0,0,0),0,(0,0,255,0,0,0,0,0,0),0))
        self.assertEqual(stream.measure(self.solid(255,255,255),64,64),stream.Stats((2030,2030,2030),2030,(2030,0,255,2030,2030,2030,2030,2030,2030),0))
        red=stream.measure(self.solid(255,0,0),64,64)
        self.assertEqual(red.maxscl,(1274,140,33));self.assertEqual(red.average,1274)
        self.assertEqual(red.percentiles,(1274,0,255,1274,1274,1274,1274,1274,1274))
        low=stream.measure(self.solid(128,128,128),64,64)
        self.assertEqual(low.maxscl,(438,438,438));self.assertNotEqual(low.average,red.average)
        frame=np.zeros((64,64,4),dtype=np.uint8);frame[:,32:,:3]=255
        split=stream.measure(frame.tobytes(),64,64,1)
        self.assertEqual(split.average,1015);self.assertEqual(split.fraction,0)
        self.assertEqual(split.percentiles,(0,0,255,0,0,2030,2030,2030,2030))
        with self.assertRaises(stream.StreamError):stream.measure(b'bad',64,64)

    def test_appversion1_exact_reserved_slots_and_9998_rank(self):
        frame=np.zeros((100,100,4),dtype=np.uint8)
        frame.reshape(-1,4)[-50:,:3]=255
        s=stream.measure(frame.tobytes(),100,100,1)
        # Only 0.5% are white: literal 99th would be black, 99.98th is white.
        self.assertEqual(s.percentiles,(0,0,255,0,0,0,0,0,2030))
        self.assertEqual(s.fraction,0)
        # Independent native C++ fixture golden (same T.35 envelope and fields).
        fixture=stream.Stats((2030,1000,500),453,(0,0,255,2,200,500,1000,2030,2030),0)
        expected='b5003c00010401400000000fdc03e800fa0071640800002800005003fcc800099003225807d2d00fa2f81fbb181fb80000'
        self.assertEqual(stream.t35_payload(fixture).hex(),expected)
        self.assertEqual(len(stream.t35_payload(fixture)),49)
        for invalid in (stream.Stats(fixture.maxscl,fixture.average,(0,2,255,*fixture.percentiles[3:]),0),
                        stream.Stats(fixture.maxscl,fixture.average,fixture.percentiles,1),
                        stream.Stats(fixture.maxscl,fixture.average,(*fixture.percentiles[:-1],2031),0)):
            with self.assertRaises(stream.StreamError):stream.t35_payload(invalid)

    def test_stratified_grid_reads_real_samples(self):
        w,h=216,108; a=np.zeros((h,w,4),dtype=np.uint8);a[:,:,3]=255
        a[:,::12,:3]=255 # fixed stride would call the whole image white
        true=stream.measure(a.tobytes(),w,h,1)
        estimate=stream.measure(a.tobytes(),w,h,12)
        self.assertEqual(estimate.maxscl,(2030,2030,2030))
        self.assertLess(abs(estimate.average-true.average),100)
        self.assertNotEqual(estimate.average,2030)
        self.assertEqual(estimate,stream.measure(a.tobytes(),w,h,12))

    def test_duplicate_and_invalid_picture_rejected(self):
        packet=b'\x00\x00\x01\x40\x01\x00\x11\x00\x00\x01\x26\x01\x80\x11'
        s=stream.measure(self.solid(128,128,128),64,64);hdr=stream.insert_sei(packet,s)
        self.assertIn(b'\x00\x00\x00\x01\x4e\x01',hdr)
        self.assertEqual(hdr[:7],packet[:7]);self.assertTrue(hdr.endswith(packet[7:]))
        with self.assertRaises(stream.StreamError):stream.insert_sei(hdr,s)
        with self.assertRaises(stream.StreamError):stream.insert_sei(packet+packet,s)
        with self.assertRaises(stream.StreamError):stream.insert_sei(b'\x00\x00\x01\x02\x01\x00',s)
        with self.assertRaises(stream.StreamError):stream.insert_sei(b'\x00\x00\x01\x40\x01\x80',s)

    def test_local_nal_bounds_and_reserved_picture_types(self):
        def nal(kind,payload=b'\x80'):
            return b'\x00\x00\x01'+bytes((kind<<1,1))+payload
        stats=stream.measure(self.solid(128,128,128),64,64)
        picture=nal(19)
        for reserved in range(22,32):
            with self.assertRaises(stream.StreamError):stream.insert_sei(nal(reserved),stats)
        # Header-only NALs must not borrow bytes from the next start code.
        for bad in (nal(32,b'')+picture,nal(32,b'\x00\x00\x00')+picture,
                    picture+nal(19,b'')+nal(35)):
            with self.assertRaises(stream.StreamError):stream.insert_sei(bad,stats)
        # Early rejection requires only the next match, not a list of all matches.
        class LimitedStarts:
            def finditer(self,data):
                for i,match in enumerate(re.finditer(rb'\x00\x00(?:\x00)?\x01',data)):
                    if i>=2:raise AssertionError('read past first invalid NAL')
                    yield match
        with mock.patch.object(stream,'START_CODE',LimitedStarts()):
            with self.assertRaises(stream.StreamError):
                stream.insert_sei(nal(32,b'')+picture+nal(35),stats)

    def test_terminal_nals_have_empty_rbsp_and_follow_picture(self):
        def nal(kind,payload=b'\x80',tid=1):
            return b'\x00\x00\x01'+bytes((kind<<1,tid))+payload
        stats=stream.measure(self.solid(128,128,128),64,64)
        picture=nal(19);eos=nal(36,b'');eob=nal(37,b'')
        for packet in (picture+eos,picture+eob,picture+eos+eob):
            self.assertTrue(stream.insert_sei(packet,stats).endswith(packet))
        for bad in (eos,eos+picture,picture+eob+eos,picture+eos+nal(19),
                    picture+nal(36),picture+nal(36,b'',tid=2)):
            with self.assertRaises(stream.StreamError):stream.insert_sei(bad,stats)

    def test_t35_signature_stays_inside_declared_message(self):
        # A short unrelated T.35 and a second SEI message happen to share the
        # six signature bytes across their boundary; neither is HDR10+.
        rbsp=bytes((4,1,0xb5,0,60,0,1,4))+bytes([0x55])*57+b'\x80'
        self.assertFalse(stream.registered_t35_present(stream.escape_rbsp(rbsp)))

    def test_rate_selection(self):
        for fps in (Fraction(120),Fraction(90),Fraction(60),Fraction('59.94'),Fraction(24)):
            selected=[i for i in range(1200) if stream.selected(i,Fraction(120),fps)]
            self.assertLessEqual(abs(len(selected)-10*float(fps)),1)
            self.assertEqual(selected[0],0)
        self.assertEqual([i for i in range(6) if stream.selected(i,Fraction(120),Fraction(60))],[0,2,4])

    def framecrc(self,packet,pts=0,dts=0,duration=1,checksum=None,tb='1/120'):
        c=zlib.adler32(packet,0) if checksum is None else checksum
        return io.BytesIO((f'#tb 0: {tb}\n0, {dts}, {pts}, {duration}, {len(packet)}, 0x{c:08x}\n').encode()+packet)

    def test_frame_identity_fail_closed(self):
        p=b'\x00\x00\x01\x26\x01\x80\x11'
        self.assertEqual(stream.read_packet(self.framecrc(p),0,Fraction(120)),p)
        for bad in (dict(pts=1),dict(dts=1),dict(duration=2),dict(checksum=0),dict(tb='1/60')):
            with self.assertRaises(stream.StreamError):stream.read_packet(self.framecrc(p,**bad),0,Fraction(120))
        x=self.framecrc(p).getvalue()[:-1]
        with self.assertRaises(EOFError):stream.read_packet(io.BytesIO(x),0,Fraction(120))

    def test_partial_thread_start_releases_owned_pipeline(self):
        for stuck_child in (False,True):
            with self.subTest(stuck_child=stuck_child):
                # No actual process, thread, device, file or transport is opened.
                proc=mock.Mock()
                proc.stdin=io.BytesIO()
                proc.stdout=io.BytesIO()
                proc.stderr=io.BytesIO()
                proc.poll.return_value=None
                if stuck_child:
                    proc.wait.side_effect=[stream.subprocess.TimeoutExpired('fixture',2),
                                           stream.subprocess.TimeoutExpired('fixture',2)]
                else:
                    proc.wait.return_value=0
                job=mock.Mock()
                started=mock.Mock()
                unstarted=mock.Mock()
                unstarted.start.side_effect=RuntimeError('synthetic thread start failure')
                unstarted.join.side_effect=AssertionError('joined unstarted thread')
                targets=[]
                def fake_thread(*,target,daemon):
                    self.assertTrue(daemon)
                    targets.append(target)
                    return started if len(targets)==1 else unstarted
                send=mock.Mock()
                with mock.patch.object(stream.subprocess,'Popen',return_value=proc), \
                     mock.patch.object(stream,'KillJob',return_value=job), \
                     mock.patch.object(stream.threading,'Thread',side_effect=fake_thread):
                    expected=stream.subprocess.TimeoutExpired if stuck_child else RuntimeError
                    with self.assertRaises(expected) as raised:
                        stream.run_pipeline('fixture',256,256,Fraction(120),Fraction(60),50,(),send)
                if not stuck_child:
                    self.assertEqual(str(raised.exception),'synthetic thread start failure')
                    proc.kill.assert_not_called()
                else:
                    proc.kill.assert_called_once_with()
                self.assertEqual(proc.wait.call_args_list,
                                 [mock.call(timeout=2)]*(2 if stuck_child else 1))
                proc.terminate.assert_called_once_with()
                job.close.assert_called_once_with()
                started.join.assert_called_once_with(timeout=2)
                unstarted.join.assert_not_called()
                send.assert_not_called()
                self.assertEqual(len(targets),2)
                self.assertTrue(all(pipe.closed for pipe in (proc.stdin,proc.stdout,proc.stderr)))
                targets[1]() # shutdown-time closed stderr is not an unhandled thread error

if __name__=='__main__':unittest.main()
