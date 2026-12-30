"""Offline window-flag parser and nonconsuming socket evidence tests."""
from pathlib import Path
import socket
import sys
import unittest
from unittest.mock import Mock

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools" / "diagnostics"))
import direct_video_reconnect_probe as direct
import display_idle_probe as p


def window(flags="FULLSCREEN LAYOUT_IN_SCREEN", title="com.vrfusion.tracker/.MainActivity",
           user="u0", visibility="0x0", have="true", index=0):
    return (f"  Window #{index} Window{{abcdef {user} {title}}}:\n"
            "    mAttrs={(0,0)(fillxfill)\n"
            f"      fl={flags}\n"
            f"    mViewVisibility={visibility} mHaveFrame={have} mObscured=false\n")


class WindowFlag(unittest.TestCase):
    def test_exact_target_and_real_flags(self):
        other = window("KEEP_SCREEN_ON", title="other.app/.MainActivity", index=1)
        self.assertFalse(p.screen_keep_flag(window() + other))
        self.assertTrue(p.screen_keep_flag(window("FULLSCREEN KEEP_SCREEN_ON")))
        self.assertTrue(p.screen_keep_flag(window("KEEP_SCREEN_ON", title="com.vrfusion.tracker/com.vrfusion.tracker.MainActivity")))
        self.assertFalse(p.screen_keep_flag(window("0x00000400")))
        self.assertTrue(p.screen_keep_flag(window("0x00000480")))

    def test_unknown_not_false(self):
        for malformed in ("", window(title="com.vrfusion.tracker/.MainActivityFake"), window(user="u10"),
                          window(visibility="0x8"), window(have="false"), window(flags=""),
                          window(flags="0x80 UNKNOWN"), window(flags="???"),
                          window() + window(index=1), window().replace("fl=", "other="),
                          window().replace("mHaveFrame=true", "mHaveFrame=true mHaveFrame=false")):
            with self.assertRaises(direct.ProbeError):
                p.screen_keep_flag(malformed)

    def test_socket_peek_proves_not_eof_without_consuming(self):
        sock = Mock()
        sock.recv.side_effect = socket.timeout()
        self.assertTrue(p.still_open(sock))
        sock.recv.assert_called_once_with(1, socket.MSG_PEEK)
        for exc in (ConnectionResetError(), ConnectionAbortedError(), BrokenPipeError()):
            sock.recv.side_effect = exc
            self.assertFalse(p.still_open(sock))
        sock.recv.side_effect = None
        for data in (b"", b"unexpected"):
            sock.recv.return_value = data
            self.assertFalse(p.still_open(sock))


if __name__ == "__main__":
    unittest.main()
