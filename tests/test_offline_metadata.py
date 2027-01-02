"""Offline entry point and configuration checks. No sockets or subprocesses."""

import ast
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch
from xml.etree import ElementTree

import VRFusion_Control_Center as control


ROOT = Path(__file__).resolve().parents[1]


class LegacyControlCenterTests(unittest.TestCase):
    def setUp(self):
        # Do not create a Tk window or start polling in tests.
        self.ui = control.VRFusionControlCenter.__new__(control.VRFusionControlCenter)
        self.ui.connection_type = "WI-FI"
        self.ui.is_connected = True
        self.ui.root = Mock()
        self.ui.log = Mock()
        self.ui.btn_start_vr = Mock()
        self.ui.btn_stop_vr = Mock()
        self.ui.polling_active = True
        self.ui.start_process = None
        self.ui._start_stop_requested = False
        self.ui.stop_result = None
        self.ui.serial = "fixture-usb"
        self.ui.adb_target = self.ui.serial
        self.ui.adb_wifi_host = None

    def test_driver_timeout_clears_radar_and_direct_imu(self):
        with patch.object(control.time, "monotonic", return_value=42):
            self.assertTrue(self.ui._parse_stat("STAT:OBS=0.42;OBS_AGE=500;IMU_ALIVE=1;IMU_AGE=0;KINECT=1"))
            self.assertEqual(self.ui._current_obstacle_distance(), 0.42)
            self.assertFalse(self.ui._parse_stat(""))
            self.assertIsNone(self.ui._current_obstacle_distance())
            self.assertFalse(self.ui.imu_alive)
            self.assertFalse(self.ui.kinect_tracking)
            self.assertFalse(self.ui.is_connected)

    def test_valid_sample_expires_without_a_new_poll(self):
        with patch.object(control.time, "monotonic", return_value=10):
            self.ui._parse_stat("STAT:OBS=99;OBS_AGE=750")
            self.assertEqual(self.ui._current_obstacle_distance(), 99)
        with patch.object(control.time, "monotonic", return_value=10.25):
            self.assertIsNone(self.ui._current_obstacle_distance())

    def test_expired_imu_does_not_count_as_a_direct_phone_link(self):
        self.ui._parse_stat("STAT:IMU_ALIVE=1;IMU_AGE=2000")
        self.assertFalse(self.ui.imu_alive)
        self.assertFalse(self.ui.is_connected)

    def test_imu_age_must_be_explicit_and_unambiguous(self):
        for age in ("", ";IMU_AGE=", ";IMU_AGE=-1", ";IMU_AGE=2000",
                    ";IMU_AGE=500;IMU_AGE=0", ";IMU_AGE=0;IMU_ALIVE=1"):
            with self.subTest(age=age):
                self.ui.connection_type = "WI-FI"
                self.ui.is_connected = True
                self.ui._parse_stat("STAT:IMU_ALIVE=1;YAW=1;PITCH=2;ROLL=3" + age)
                self.assertFalse(self.ui.imu_alive)
                self.assertFalse(self.ui.is_connected)
                self.assertEqual(self.ui._orientation_labels(), ("—", "—", "—"))
        for age in (0, 1999):
            with patch.object(control.time, "monotonic", return_value=33):
                self.ui._parse_stat(f"STAT:IMU_ALIVE=1;IMU_AGE={age};YAW=1;PITCH=2;ROLL=3")
                self.assertTrue(self.ui.imu_alive)
                self.assertEqual(self.ui._orientation_labels(), ("+1.0°", "+2.0°", "+3.0°"))
        for route in ("USB", "WI-FI (ADB)"):
            self.ui.connection_type = route
            self.ui.is_connected = True
            self.ui._parse_stat("STAT:IMU_ALIVE=1;YAW=1;PITCH=2;ROLL=3")
            self.assertFalse(self.ui.imu_alive)
            self.assertTrue(self.ui.is_connected)
            self.assertEqual(self.ui.connection_type, route)

    def test_duplicate_angles_or_radar_fields_are_not_fresh_evidence(self):
        with patch.object(control.time, "monotonic", return_value=33):
            self.ui._parse_stat("STAT:IMU_ALIVE=1;IMU_AGE=0;YAW=1;YAW=2;PITCH=2;ROLL=3")
            self.assertTrue(self.ui.imu_alive)
            self.assertEqual(self.ui._orientation_labels(), ("—", "—", "—"))
            for sample in ("OBS=1;OBS=99;OBS_AGE=0", "OBS=99;OBS_AGE=999;obs_age=0"):
                self.ui._parse_stat("STAT:" + sample)
                self.assertIsNone(self.ui._current_obstacle_distance())

    def test_orientation_expires_and_missing_sample_is_not_zero(self):
        with patch.object(control.time, "monotonic", return_value=33):
            self.ui._parse_stat("STAT:IMU_ALIVE=1;IMU_AGE=500;YAW=0;PITCH=-2.5;ROLL=1")
            self.assertEqual(self.ui._orientation_labels(), ("+0.0°", "-2.5°", "+1.0°"))
        with patch.object(control.time, "monotonic", return_value=34.5):
            self.assertEqual(self.ui._orientation_labels(), ("—", "—", "—"))
            for stat in ("", "STAT:IMU_ALIVE=1;YAW=0", "STAT:IMU_ALIVE=1;YAW=inf;PITCH=0;ROLL=0"):
                self.ui._parse_stat(stat)
                self.assertEqual(self.ui._orientation_labels(), ("—", "—", "—"))

    def test_legacy_or_invalid_radar_is_unknown(self):
        for stat in ("OBS=99", "OBS=NaN;OBS_AGE=100", "OBS=99;OBS_AGE=-5", "OBS=99;OBS_AGE=1000"):
            with self.subTest(stat=stat):
                self.ui._parse_stat("STAT:" + stat)
                self.assertIsNone(self.ui._current_obstacle_distance())

    def test_never_selects_an_ambiguous_or_unrelated_adb_device(self):
        rows = "List of devices attached\nUSB-01\tdevice\nUSB-02\tdevice\n192.168.31.124:5555\tdevice\n192.0.2.15:37117\tdevice\n"
        select = control._adb_serial_for_phone
        self.assertIsNone(select(rows, "", None))
        self.assertEqual(select(rows, "", "USB-02"), "USB-02")
        self.assertIsNone(select(rows, "", "USB-missing"))
        self.assertEqual(select(rows, "192.0.2.15", None), "192.0.2.15:37117")
        self.assertIsNone(select(rows, "192.168.31.124", "192.168.31.124:5555"))

    def test_start_uses_the_shared_launcher_and_exact_phone(self):
        self.ui.log = Mock()
        self.ui.stop_result = None
        self.ui.serial = "192.0.2.15:5555"
        self.ui.adb_target = self.ui.serial
        self.ui.adb_wifi_host = "192.0.2.15"
        with patch.object(control.subprocess, "Popen") as start:
            self.ui.action_start_vr()
        command = start.call_args.args[0]
        self.assertEqual(Path(command[-1]).name, "Start_VR_Session.bat")
        env = start.call_args.kwargs["env"]
        self.assertEqual(env["VRFUSION_ADB_SERIAL"], "192.0.2.15:5555")
        self.assertEqual(env["VRFUSION_PHONE_IP"], "192.0.2.15")

    def test_duplicate_start_retains_exact_owner_until_terminal_and_reenables(self):
        first = Mock()
        first.poll.side_effect = [None, 42]
        second = Mock()
        with patch.object(control.subprocess, "Popen", side_effect=[first, second]) as start:
            self.ui.action_start_vr()
            self.ui.action_start_vr()
            start.assert_called_once()
            self.assertIs(self.ui.start_process, first)
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.DISABLED)
            self.ui.btn_stop_vr.config.assert_called_with(state=control.tk.NORMAL)
            first_callback = self.ui.root.after.call_args.args[1]
            first_callback()  # Still alive, same request is retained.
            self.assertIs(self.ui.start_process, first)
            self.ui.action_start_vr()
            start.assert_called_once()
            self.ui.root.after.call_args.args[1]()  # Exact process exits 42.
            self.assertIsNone(self.ui.start_process)
            self.assertIn("код 42", self.ui.log.call_args.args[0])
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.NORMAL)
            self.ui.action_start_vr()
            self.assertIs(self.ui.start_process, second)
            self.assertEqual(start.call_count, 2)
            first_callback()  # Old callback cannot touch the replacement.
            self.assertIs(self.ui.start_process, second)
            second.poll.assert_not_called()
            self.assertIn("Запрошен запуск", self.ui.log.call_args.args[0])

    def test_zero_exit_is_neutral_and_spawn_failure_allows_retry(self):
        proc = Mock()
        proc.poll.return_value = 0
        with patch.object(control.subprocess, "Popen", side_effect=[OSError("fixture"), proc]) as start:
            self.ui.action_start_vr()
            self.assertIsNone(self.ui.start_process)
            self.assertIn("Не удалось запустить", self.ui.log.call_args.args[0])
            self.ui.action_start_vr()
            self.assertEqual(start.call_count, 2)
            self.ui.root.after.call_args.args[1]()
            self.assertIsNone(self.ui.start_process)
            self.assertIn("Активный поток не подтверждён", self.ui.log.call_args.args[0])
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.NORMAL)

    def test_stop_race_retains_start_owner_and_owns_terminal_message(self):
        proc = Mock()
        proc.poll.side_effect = [None, 0]
        idle = Mock(returncode=0, stdout="VRFUSION_STOP status=idle\n")
        stopped = Mock(returncode=0, stdout="VRFUSION_STOP status=stopped\n")
        with patch.object(control.subprocess, "Popen", return_value=proc) as start, \
                patch.object(control.subprocess, "run", side_effect=[idle, stopped]) as stop, \
                patch.object(control.threading, "Thread", side_effect=lambda *, target, daemon: Mock(start=target)), \
                patch.object(control.time, "sleep"):
            self.ui.action_start_vr()
            self.ui.action_start_vr()  # Must not discard the pending owner.
            start_callback = self.ui.root.after.call_args.args[1]
            self.ui.action_stop_vr()  # Idle is retried while exact owner is alive.
            start.assert_called_once()
            self.assertEqual(stop.call_count, 2)
            self.assertIs(self.ui.start_process, proc)
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.DISABLED)
            self.ui.btn_stop_vr.config.assert_called_with(state=control.tk.DISABLED)
            stop_callback = self.ui.root.after.call_args.args[1]
            stop_callback()
            self.assertIsNone(self.ui.stop_result)
            self.assertEqual(self.ui.log.call_args.args[0], "Поток остановлен. SteamVR не закрывался.")
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.DISABLED)
            # Start exits after the confirmed stop: no contradictory neutral log.
            start_callback()
            self.assertIsNone(self.ui.start_process)
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.NORMAL)
            self.assertEqual(self.ui.log.call_args.args[0], "Поток остановлен. SteamVR не закрывался.")
            stop_callback()  # Stale stop callback is harmless as well.
            self.assertIsNone(self.ui.stop_result)

    def test_stop_worker_spawn_failure_preserves_pending_start_and_retry(self):
        proc = Mock()
        proc.poll.return_value = 3
        with patch.object(control.subprocess, "Popen", return_value=proc), \
                patch.object(control.threading, "Thread", return_value=Mock(start=Mock(side_effect=RuntimeError("fixture")))):
            self.ui.action_start_vr()
            start_callback = self.ui.root.after.call_args.args[1]
            self.ui.action_stop_vr()
            self.assertIsNone(self.ui.stop_result)
            self.assertIs(self.ui.start_process, proc)
            self.assertFalse(self.ui._start_stop_requested)
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.DISABLED)
            self.ui.btn_stop_vr.config.assert_called_with(state=control.tk.NORMAL)
            self.assertIn("Не удалось запустить остановку", self.ui.log.call_args.args[0])
            start_callback()
            self.assertIn("код 3", self.ui.log.call_args.args[0])
            self.ui.btn_start_vr.config.assert_called_with(state=control.tk.NORMAL)

    def test_legacy_microphone_button_is_disabled_and_state_is_unknown(self):
        # Check the real widget construction without creating a Tk window.
        tree = ast.parse((ROOT / "VRFusion_Control_Center.py").read_text(encoding="utf-8"))
        buttons = [node.value for node in ast.walk(tree) if isinstance(node, ast.Assign)
                   and any(isinstance(target, ast.Attribute) and target.attr == "btn_mic"
                           for target in node.targets)]
        self.assertEqual(len(buttons), 1)
        keywords = {kw.arg: kw.value for kw in buttons[0].keywords}
        self.assertEqual(ast.unparse(keywords["state"]), "tk.DISABLED")
        self.assertEqual(ast.unparse(keywords["command"]), "self.action_toggle_mic")
        self.assertIn("Н/Д", ast.literal_eval(keywords["text"]))
        self.assertIn("основной UI", ast.literal_eval(keywords["text"]))
        self.assertFalse(any(isinstance(node, ast.Attribute) and node.attr == "mic_on"
                             for node in ast.walk(tree)))

    def test_legacy_microphone_action_and_direct_verbs_never_send(self):
        self.ui.log = Mock()
        self.ui.btn_mic = Mock()
        with patch.object(control.threading, "Thread") as thread, \
                patch.object(control.socket, "socket") as sock, \
                patch.object(control.subprocess, "run") as run:
            with patch.object(self.ui, "send_phone_command") as send:
                self.ui.action_toggle_mic()
                send.assert_not_called()
            self.ui.btn_mic.config.assert_not_called()
            self.assertFalse(hasattr(self.ui, "mic_on"))
            for verb in ("TOGGLE_MIC", "MIC_ON", "MIC_OFF"):
                for command in (verb, " \t"+verb.lower()+"\r\n", verb+" ignored",
                                "\x00"+verb+"\x1f", "SCALE 1\n"+verb, "CMD:"+verb,
                                " \tCMD: "+verb, "cmd:"+verb.lower()+" ignored",
                                "SCALE 1\r\nCMD:"+verb, "CMD: CMD: "+verb):
                    with self.subTest(command=command):
                        self.ui.log.reset_mock()
                        self.ui.send_phone_command(command)
                        self.ui.log.assert_called_once_with(control.LEGACY_MIC_UNAVAILABLE)
            thread.assert_not_called()
            sock.assert_not_called()
            run.assert_not_called()
        self.assertIn("vrfusion_ui.exe", control.LEGACY_MIC_UNAVAILABLE)

    def test_legacy_playback_mute_and_other_phone_controls_keep_existing_routes(self):
        self.ui.log = Mock()
        self.ui.serial = "fixture-usb"
        self.ui.phone_ip = "192.0.2.15"
        for command in ("AUDIO_MUTE", "AUDIO_UNMUTE", "AUDIO_TOGGLE", "SET_ROLL 1", "TOGGLE_HUD",
                        "CMD:SET_ROLL 1", " CMD: AUDIO_MUTE", "CMD: CMD: SET_ROLL 1"):
            with self.subTest(command=command), \
                    patch.object(control.threading, "Thread", side_effect=lambda *, target, daemon: Mock(start=target)) as thread, \
                    patch.object(control.socket, "socket") as sock, \
                    patch.object(control.subprocess, "run") as run, \
                    patch.object(control.os.path, "exists", return_value=True):
                self.ui.send_phone_command(command)
                self.assertEqual(thread.call_count, 1)
                self.assertEqual(sock.call_count, 4)
                data=(command+"\n").encode("utf-8")
                self.assertEqual(sock.return_value.sendto.call_args_list, [
                    ((data,("127.0.0.1",control.PHONE_CMD_PORT)),{}),
                    ((data,(self.ui.phone_ip,control.PHONE_CMD_PORT)),{})])
                self.assertEqual(sock.return_value.sendall.call_count, 2)
                sock.return_value.sendall.assert_called_with(data)
                run.assert_called_once()
                self.assertEqual(run.call_args.args[0][-1], f"'{command}'")
        self.ui.log.assert_not_called()

    def test_stop_button_waits_for_confirmed_cleanup(self):
        self.ui.log = Mock()
        self.ui.root = Mock()
        self.ui.stop_result = None
        self.ui.start_process = None
        completed = Mock(returncode=0, stdout="VRFUSION_STOP status=stopped\n")
        with patch.object(control.subprocess, "run", return_value=completed) as stop, \
                patch.object(control.threading, "Thread", side_effect=lambda *, target, daemon: Mock(start=target)):
            self.ui.action_stop_vr()
            self.ui.action_stop_vr()  # No duplicate request while the result is pending.
        stop.assert_called_once()
        self.assertEqual(stop.call_args.kwargs["timeout"], control.STOP_WAIT_SECONDS)
        command = stop.call_args.args[0]
        self.assertEqual(Path(command[-1]).name, "Stop_VR_Session.bat")
        self.assertEqual(self.ui.log.call_args.args[0], "Останавливаю поток VRFusion…")
        self.ui.root.after.call_args.args[1]()
        self.assertEqual(self.ui.log.call_args.args[0], "Поток остановлен. SteamVR не закрывался.")

    def test_stop_wait_covers_launcher_budget_and_wrapper_exit(self):
        launcher = (ROOT / "Start_VR_Session.ps1").read_text(encoding="utf-8")
        budget = sum(int(re.search(rf"(?m)^\s*\${name}\s*=\s*(\d+)\s*$", launcher)[1])
                     for name in ("stopGateTimeoutMs", "stopAckTimeoutMs", "stopOwnerTimeoutMs"))
        self.assertGreaterEqual(control.STOP_WAIT_SECONDS, budget / 1000 + 5)
        self.assertEqual(control.STOP_WAIT_SECONDS, 60)

    def test_stop_outcomes_do_not_mistake_idle_or_error_for_cleanup(self):
        outcome = control._stop_outcome
        self.assertEqual(outcome(0, "VRFUSION_STOP status=idle"), "idle")
        self.assertEqual(outcome(2, "VRFUSION_STOP status=timeout"), "timeout")
        self.assertEqual(outcome(1, "VRFUSION_STOP status=stopped"), "failed")
        self.assertEqual(outcome(0, "No marker"), "failed")

    @unittest.skipUnless(os.name == "nt", "requires Windows cmd")
    def test_windows_fallback_can_read_stop_wrapper_in_a_path_with_spaces(self):
        with tempfile.TemporaryDirectory(prefix="vrfusion stop fixture ") as directory:
            path = Path(directory) / "Stop_VR_Session.bat"
            path.write_text("@echo off\necho VRFUSION_STOP status=idle\nexit /b 0\n", encoding="ascii")
            with patch.object(control, "VR_DIR", directory):
                result = subprocess.run(self.ui._session_command(stop=True), capture_output=True,
                                        text=True, timeout=5, cwd=directory)
        self.assertEqual(control._stop_outcome(result.returncode, result.stdout), "idle", result.stderr)

    def test_automatic_adb_target_must_be_an_exact_ordinary_ipv4_endpoint(self):
        self.assertEqual(control._wifi_adb_endpoint("192.0.2.15:5555"), "192.0.2.15")
        for value in ("192.168.31.124:5555", "127.0.0.1:5555", "192.0.2.15:65536", "adb-phone.local:5555", "USB01"):
            self.assertIsNone(control._wifi_adb_endpoint(value))


class MetadataTests(unittest.TestCase):
    def test_import_of_hardware_diagnostic_does_not_contact_driver(self):
        with patch.object(control.socket, "socket") as socket:
            runpy.run_path(str(ROOT / "tests/test_kinect_functions.py"))
        socket.assert_not_called()

    def test_dual_controller_bindings_are_present_in_profile_and_driver(self):
        path = ROOT / "driver_vrfusion/resources/input/vrfusion_controller_profile.json"
        sources = json.loads(path.read_text(encoding="utf-8"))["input_source"]
        code = (ROOT / "driver_vrfusion/src/driver_vrfusion.cpp").read_text(encoding="utf-8-sig")
        registered = set(re.findall(r'Create(?:Boolean|Scalar|Haptic)Component\s*\([^,]+,\s*"([^"]+)"', code))
        for name in ("a", "b", "x", "y", "thumbstick", "joystick"):
            with self.subTest(name=name):
                self.assertIn(f"/input/{name}", sources)
                self.assertIn(f"/input/{name}/click", registered)
        self.assertEqual(sources["/output/haptic"]["type"], "vibration")
        self.assertIn("/output/haptic", registered)

    def test_android_launcher_targets_components_in_the_built_manifest(self):
        manifest = ElementTree.parse(ROOT / "app_src/AndroidManifest.xml").getroot()
        namespace = "{http://schemas.android.com/apk/res/android}"
        launcher = (ROOT / "Start_VR_Session.ps1").read_text(encoding="utf-8-sig")
        package=manifest.attrib['package']
        activity=manifest.find("application/activity")
        self.assertIn(f"{package}/{activity.attrib[f'{namespace}name']}",launcher)
        # Modern PC ownership intentionally launches the service by a
        # package-scoped manifest action; an explicit old component would
        # bypass the new-PC-session intent contract on legacy APKs.
        service=manifest.find("application/service")
        self.assertEqual(service.attrib[f"{namespace}name"],".VRFusionService")
        self.assertEqual(service.attrib[f"{namespace}exported"],"true")
        self.assertEqual(service.attrib[f"{namespace}enabled"],"true")
        actions={node.attrib[f"{namespace}name"] for node in service.findall("intent-filter/action")}
        expected=f"{package}.PC_START"
        self.assertIn(expected,actions)
        self.assertIn(f"-a {expected} -p {package}",launcher)
        self.assertNotIn(f"start-foreground-service --user 0 -a {package}.START",launcher)


if __name__ == "__main__":
    unittest.main()
