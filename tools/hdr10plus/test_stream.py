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

    def test_framecrc_initial_header_line_and_byte_budgets(self):
        packet=b'\x00\x00\x01\x26\x01\x80\x11'
        tb,_,record=self.framecrc(packet).getvalue().partition(b'\n')
        tb+=b'\n'; fps=Fraction(120)
        # Exactly 64 comment lines (including timebase) are accepted.
        prefix=b'#\n'*63+tb
        self.assertEqual(stream.read_packet(io.BytesIO(prefix+record),0,fps),packet)
        source=io.BytesIO(prefix+b'#\n'+record)
        with self.assertRaisesRegex(stream.StreamError,'framecrc header budget exceeded'):
            stream.read_packet(source,0,fps)
        self.assertEqual(source.tell(),len(prefix)+2)  # no record or payload consumed
        # Independently reach 64 KiB with fewer than 64 bounded lines.
        def comments(size):
            lines=[]
            while size:
                count=min(size,4096)
                if size-count==1:count-=1
                self.assertGreaterEqual(count,2)
                lines.append(b'#'+b'x'*(count-2)+b'\n');size-=count
            return b''.join(lines)
        prefix=tb+comments(64*1024-len(tb))
        self.assertEqual(len(prefix),64*1024)
        self.assertEqual(stream.read_packet(io.BytesIO(prefix+record),0,fps),packet)
        prefix=tb+comments(64*1024+1-len(tb))
        source=io.BytesIO(prefix+record)
        with self.assertRaisesRegex(stream.StreamError,'framecrc header budget exceeded'):
            stream.read_packet(source,0,fps)
        self.assertEqual(source.tell(),len(prefix))

    def test_framecrc_timebase_singleton_and_typed_failures(self):
        packet=b'\x00\x00\x00\x01\x26\x01\x80\x11'
        tb,_,record=self.framecrc(packet).getvalue().partition(b'\n')
        tb+=b'\n'; fps=Fraction(120)
        self.assertEqual(stream.read_packet(io.BytesIO(b'#software: fixture\n#tbsomething: free comment\n'+tb+b'#codec_id 0: hevc\n'+record),0,fps),packet)
        for malformed in (b'#tb 1: 1/60\n',b'#tb 0 : 1/120\n',b'#tb  0: 1/120\n',
                          b'#tb 0\n',b'#tb\t0: 1/120\n',b'#tb\n',b'#tb: 1/120\n'):
            for before in (True,False):
                with self.subTest(malformed=malformed,before=before):
                    prefix=malformed+tb if before else tb+malformed
                    source=io.BytesIO(prefix+record)
                    with self.assertRaisesRegex(stream.StreamError,'invalid encoder timebase'):
                        stream.read_packet(source,0,fps)
                    self.assertEqual(source.tell(),len(malformed) if before else len(prefix))
        for extra in (tb,b'#tb 0: 1/60\n'):
            with self.assertRaisesRegex(stream.StreamError,'duplicate encoder timebase'):
                stream.read_packet(io.BytesIO(tb+extra+record),0,fps)
        # Invalid AVRational text is rejected before Fraction can evaluate it,
        # including a very short representation of an enormous exponent.
        for invalid in (b'',b'1/0',b'0/120',b'not-a-number',b'\xff',b'1e1000000000',
                        b'0.5',b'-1/120',b'1/-120',b'+1/120',b'1_0/120',b'1 /120',
                        b'2147483648/120',b'1/2147483648',b'00000000001/120',b'1/00000000120'):
            with self.subTest(invalid=invalid):
                with mock.patch.object(stream,'Fraction',wraps=Fraction) as constructor:
                    with self.assertRaisesRegex(stream.StreamError,'invalid encoder timebase'):
                        stream.read_packet(io.BytesIO(b'#tb 0: '+invalid+b'\n'+record),0,fps)
                    constructor.assert_not_called()
        for text,rate in ((b'1001/60000',Fraction(60000,1001)),
                          (b'2147483646/2147483647',Fraction(2147483647,2147483646)),
                          (b'2147483647/2147483647',Fraction(1)),
                          (b'0000000001/0000000120',fps)):
            with self.subTest(text=text):
                self.assertEqual(stream.read_packet(io.BytesIO(b'#tb 0: \t'+text+b' \r\n'+record),0,rate),packet)
        with self.assertRaisesRegex(stream.StreamError,'missing encoder timebase'):
            stream.read_packet(io.BytesIO(b'#software: fixture\n'+record),0,fps)
        _,_,later=self.framecrc(packet,pts=1,dts=1).getvalue().partition(b'\n')
        self.assertEqual(stream.read_packet(io.BytesIO(later),1,fps),packet)
        with self.assertRaisesRegex(stream.StreamError,'unexpected framecrc header'):
            stream.read_packet(io.BytesIO(tb+later),1,fps)
        self.assertIsNone(stream.read_packet(io.BytesIO(),0,fps))
        self.assertIsNone(stream.read_packet(io.BytesIO(tb),0,fps))
        self.assertIsNone(stream.read_packet(io.BytesIO(b'#software: fixture\n'),0,fps))
        self.assertIsNone(stream.read_packet(io.BytesIO(),1,fps))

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
