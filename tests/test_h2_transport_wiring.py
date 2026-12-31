"""Android SDK wiring guards; pure Java/host TLS tests cover the behavior."""
import pathlib
import re
import unittest
import xml.etree.ElementTree as ET

ROOT = pathlib.Path(__file__).resolve().parents[1]
SRC = ROOT / "app_src/com/vrfusion/tracker"
NS = "{http://schemas.android.com/apk/res/android}"


def compact(name):
    return re.sub(r"\s+", "", (SRC / name).read_text(encoding="utf-8"))


class H2TransportWiring(unittest.TestCase):
    def test_exact_provider_and_local_second_gesture(self):
        provider = next(p for p in ET.parse(ROOT / "app_src/AndroidManifest.xml").findall("./application/provider")
                        if p.get(NS + "name") == ".H2PairingProvider")
        self.assertEqual(provider.get(NS + "authorities"), "com.vrfusion.tracker.h2pairing")
        self.assertEqual(provider.get(NS + "permission"), "android.permission.DUMP")
        self.assertEqual(provider.get(NS + "grantUriPermissions"), "false")
        call = compact("H2PairingProvider.java")
        self.assertLess(call.index("Binder.getCallingUid()"), call.index("H2AndroidPairing.prepareVideo(uid,arg)"))
        self.assertIn("uid!=H2PairingGate.SHELL_UID", call)
        self.assertIn('"open_h2_v1".equals(method)', call)
        pairing = compact("H2AndroidPairing.java")
        self.assertIn("Looper.myLooper()!=Looper.getMainLooper()", pairing)
        self.assertIn("GATE.transfer(owner,SystemClock.elapsedRealtime())", pairing)
        self.assertIn("if(STREAM.get()!=null)returnfalse", pairing)

    def test_exact_surface_gate_and_retirement(self):
        activity = compact("MainActivity.java")
        self.assertIn("startH2.setOnClickListener(v->{if(!armH2Video(this,dialog))", activity)
        self.assertIn("h2SurfaceFence==fence&&transport.current()", activity)
        self.assertIn("h2VideoWorker=session;VIDEO.start(session)", activity)
        self.assertIn("if(h2SurfaceFence!=null)return", activity)
        self.assertIn("if(h2Transport!=transport)return", activity)
        self.assertIn("if(h2SurfaceFence!=null){cancelH2Pairing();startVideoReceiver();}", activity)
        worker = compact("H2SurfaceVideoSession.java")
        self.assertIn("extendsVideoSession", worker)
        self.assertIn("codec.queueInputBuffer(id,0,length,pts,", worker)
        self.assertIn("codec.getOutputFormat(id)", worker)
        self.assertIn("if(!ok)releaseUncertain()", worker)

    def test_owned_loopback_and_no_legacy_sniff(self):
        ep = compact("H2LoopbackEndpoint.java")
        self.assertIn("InetAddress.getByAddress(newbyte[]{127,0,0,1})", ep)
        self.assertIn("candidate=listener.accept();listener.close();", ep)
        self.assertIn("DEADLINES.schedule(endpoint::close,ttlMs,TimeUnit.MILLISECONDS)", ep)
        self.assertIn("if(socket!=null)try{socket.close();}", ep)
        transport = compact("H2AndroidTransport.java")
        self.assertIn("H2ProvisionedOffer.parse(arg,pcPin)", transport)
        self.assertIn("newH2TlsChannel.Attempt(H2TlsChannel.Role.PHONE,selected.scope,selected.challenge", transport)
        self.assertIn("returnsocket.open(attempt)", transport)
        self.assertNotIn("H2TlsChannel", compact("VideoWorker.java"))


if __name__ == "__main__":
    unittest.main()
