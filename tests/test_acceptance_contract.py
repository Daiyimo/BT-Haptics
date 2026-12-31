# SPDX-License-Identifier: GPL-3.0-only
"""The negative tests must fail closed without a device, external network or executable."""
import contextlib
import hashlib
import io
import json
import os
import shutil
import subprocess
import struct
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import MagicMock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import acceptance_contract as gate
import verify_local_launcher as launch


def inert_engine_pe(markers):
    # Structurally bounded PE header plus a single synthetic raw section.
    # Inert bytes, not executable machine code; subprocess is always mocked.
    payload = b"\0".join(markers)
    size = max(512, (len(payload)+511)//512*512)
    data = bytearray(512+size)
    data[:2] = b"MZ"
    struct.pack_into("<I", data, 60, 128)
    data[128:132] = b"PE\0\0"
    struct.pack_into("<HH", data, 132, 0x8664, 1)
    struct.pack_into("<H", data, 148, 240)
    struct.pack_into("<H", data, 152, 0x20b)
    struct.pack_into("<I", data, 212, 512)
    struct.pack_into("<I", data, 260, 16)
    struct.pack_into("<II", data, 408, size, 512)
    data[512:512+len(payload)] = payload
    return bytes(data)


def inert_nonraw_engine(*markers):
    return inert_engine_pe((gate.RAW_CMD_MARKER, gate.RAW_DISABLED_MARKER, *markers))


class ContractTest(unittest.TestCase):
    def nonraw_fixture(self, *markers):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        exe = Path(tmp.name) / "inert.exe"
        exe.write_bytes(inert_nonraw_engine(*markers))
        return exe

    def test_raw_feature_pe_isolation_refuses_wrong_or_truncated_images_before_execution(self):
        # These literals are mandatory even if the gate's marker list regresses.
        aggregate_markers = (b"basic_buttons_single_seen=", b"axis_direction_frames_neg_center_pos=")
        for marker in aggregate_markers:
            self.assertIn(marker, gate.RAW_ONLY_MARKERS)
        raw = inert_engine_pe((gate.RAW_CMD_MARKER, *gate.RAW_ONLY_MARKERS))
        with patch.object(gate.subprocess, "run") as run:
            gate.raw_engine_policy(raw)
            for variant, marks in (("ordinary", ()), ("daily", (gate.DAILY_MARKER,)),
                                   ("lab", (gate.RECEIVER_VALIDATION_MARKER,))):
                valid = inert_nonraw_engine(*marks)
                gate.nonraw_engine_policy(valid, variant)
                for bad in (raw, valid[:-1], valid.replace(gate.RAW_DISABLED_MARKER, bytes(len(gate.RAW_DISABLED_MARKER))),
                            inert_nonraw_engine(*marks, *gate.RAW_ONLY_MARKERS)):
                    with self.assertRaises(ValueError):
                        gate.nonraw_engine_policy(bad, variant)
                for mark in gate.RAW_ONLY_MARKERS:
                    with self.subTest(variant=variant, marker=mark), self.assertRaisesRegex(ValueError,"raw-only"):
                        gate.nonraw_engine_policy(inert_nonraw_engine(*marks, mark), variant)
            x86 = bytearray(raw); struct.pack_into("<H", x86, 132, 0x14c)
            managed = bytearray(raw); managed[376] = 1
            for bad in (bytes(x86),bytes(managed),raw[:-1], inert_nonraw_engine(), raw.replace(gate.RAW_CMD_MARKER, bytes(len(gate.RAW_CMD_MARKER))),
                        inert_engine_pe((gate.RAW_CMD_MARKER, *gate.RAW_ONLY_MARKERS, gate.RAW_DISABLED_MARKER)),
                        inert_engine_pe((gate.RAW_CMD_MARKER, *gate.RAW_ONLY_MARKERS, gate.DAILY_MARKER)),
                        inert_engine_pe((gate.RAW_CMD_MARKER, *gate.RAW_ONLY_MARKERS, gate.RECEIVER_VALIDATION_MARKER))):
                with self.assertRaises(ValueError):
                    gate.raw_engine_policy(bad)
            for marker in gate.RAW_ONLY_MARKERS:
                with self.subTest(marker=marker), self.assertRaisesRegex(ValueError,"standalone raw"):
                    gate.raw_engine_policy(raw.replace(marker, bytes(len(marker))))
            with tempfile.TemporaryDirectory() as tmp:
                exe = Path(tmp) / "inert.exe"
                for fn, marks in ((gate.production_engine,()),(gate.daily_engine,(gate.DAILY_MARKER,)),
                                  (gate.lab_engine,(gate.RECEIVER_VALIDATION_MARKER,))):
                    exe.write_bytes(inert_nonraw_engine(*marks, gate.RAW_ONLY_MARKERS[1]))
                    with self.assertRaisesRegex(ValueError,"raw-only"):
                        fn(exe)
            run.assert_not_called()

    def test_raw_feature_software_suite_is_serial_and_missing_named_case_fails(self):
        names = [n for row in gate.CONTRACT["contracts"] for n in row["mustPass"].get("engine",())]
        expected = ["cargo","test","--locked","--manifest-path","engine/Cargo.toml","--no-default-features",
                    "--features","lab-raw-probe","--","--test-threads=1"]
        env={"TEMP":"synthetic"}
        with contextlib.redirect_stdout(io.StringIO()):
            with patch.object(gate,"run",return_value="\n".join("test "+n+" ... ok" for n in names)) as run:
                gate.raw_source(env)
                run.assert_called_once_with(expected,env)
            raw = next(row for row in gate.CONTRACT["contracts"] if row["id"]=="FLYDIGI-RAW-LAB-01")
            for skipped in raw["mustPass"]["engine"]:
                text="\n".join("test "+n+" ... "+("ignored" if n==skipped else "ok") for n in names)
                with patch.object(gate,"run",return_value=text), self.assertRaisesRegex(ValueError,"missing/ignored"):
                    gate.raw_source(env)

    def test_flattening_empty_suite_is_not_success(self):
        gate.validate_contract(gate.CONTRACT)
        with self.assertRaises(ValueError):
            gate.validate_contract({**gate.CONTRACT, "contracts": []})
        for suite in gate.SUITES:
            with self.assertRaisesRegex(ValueError, "missing/ignored"):
                gate.verify(suite, set())

    def test_skips_filtered_out_todos_and_passing_file_suites_are_not_case_passes(self):
        tap = "ok 1 - individual case\nok 2 - skipped # SKIP\nok 3 - planned # TODO\nok 4 - file.test.mjs\n"
        self.assertEqual(gate.parse_passes("web", tap), {"individual case", "file.test.mjs"})
        cargo = "test path::actual ... ok\ntest path::ignored ... ignored, needs hardware\n"
        self.assertEqual(gate.parse_passes("engine", cargo), {"path::actual"})
        cases = ("test_actual (__main__.ContractTest.test_actual) ... ok\n"
                 "test_missing (__main__.ContractTest.test_missing) ... skipped 'Windows only'\n"
                 "test_alias (__main__.ContractTest.test_actual) ... ok\n")
        self.assertEqual(gate.parse_passes("packaging", cases), {"__main__.ContractTest.test_actual"})

    def test_case_stream_is_separate_from_concurrent_diagnostics(self):
        with contextlib.redirect_stdout(io.StringIO()):
            out = gate.run([sys.executable, "-c",
                            "import sys; print('test path::forged ... ok', file=sys.stderr); print('test path::actual ... ok')"])
        self.assertEqual(gate.parse_passes("engine", out), {"path::actual"})
        # Real prior false red: an asynchronous native PERF diagnostic split
        # the named case and its "ok". Never repair, guess or promote that
        # fragment into evidence; emit test diagnostics on stderr instead.
        corrupted = "test path::target ... PERF hid_write count=2 p50_le_us=0\nok\ntest path::other ... ok\n"
        self.assertEqual(gate.parse_passes("engine", corrupted), {"path::other"})
        fixture = {"contracts": [{"id": "stream", "mustPass": {"engine": ["path::target"]}}]}
        with patch.object(gate, "CONTRACT", fixture), self.assertRaisesRegex(ValueError, "missing/ignored"):
            gate.verify("engine", gate.parse_passes("engine", corrupted))

    def test_another_module_cannot_impersonate_a_missing_assertion(self):
        fixture = {"contracts": [{"id": "fixture", "mustPass": {"padlink": ["feedback::cleanup"]}}]}
        actual = gate.parse_passes("padlink", "test unrelated::cleanup ... ok\ntest feedback::cleanup ... ignored\n")
        with patch.object(gate, "CONTRACT", fixture), self.assertRaisesRegex(ValueError, "feedback::cleanup"):
            gate.verify("padlink", actual)

    def test_ordinary_and_daily_share_size_budget_only_separate_lab_is_exempt(self):
        with tempfile.TemporaryDirectory() as tmp:
            p, daily, lab = (Path(tmp) / name for name in ("fixture.bin", "daily.bin", "lab.bin"))
            p.write_bytes(b"x" * 8)
            daily.write_bytes(inert_nonraw_engine(gate.DAILY_MARKER))
            lab.write_bytes(inert_nonraw_engine(gate.RECEIVER_VALIDATION_MARKER))
            with patch.dict(gate.CONTRACT, fullPlayerMaxBytes=7):
                with self.assertRaisesRegex(ValueError, "budget"):
                    gate.image_policy(p)
                with self.assertRaisesRegex(ValueError, "budget"):
                    gate.candidate_image_policy(p, daily, "daily")
                gate.candidate_image_policy(p, lab, "lab")
                with self.assertRaisesRegex(ValueError, "variant"):
                    gate.candidate_image_policy(p, daily, "lab")
                p.write_bytes(b"x" * 7)
                gate.image_policy(p)
                gate.candidate_image_policy(p, daily, "daily")
                with self.assertRaisesRegex(ValueError, "variant"):
                    gate.candidate_image_policy(p, lab, "daily")

    def test_rc27_archived_page_stop_requires_real_active_output_and_subjective_not_rf(self):
        # This is an immutable, anonymous record of two historical real-device
        # observations, not a new hardware test or authority to enable output.
        record = json.loads((gate.ROOT / "tests/fixtures/rc27-page-stop-evidence.json").read_text("utf8"))
        def validate(evidence):
            self.assertEqual(evidence["schema"], "bt-wireless-page-stop-evidence-v1")
            self.assertEqual(evidence["candidate"], {
                "version": "1.3.0-rc.27", "variant": "independent-daily",
                "sourceCommit": "4a29831bba702fa8da7cba369674e4c9981a0a06",
                "playerSha256": "4671E31AA965994F11FDB4EA8109ADE5A6C071F2D748816B719A9A6044526C74",
                "engineSha256": "1E866AF456EEAF331C9010568182F552538FC674CBEE111706269CB82C1BD5B9"})
            scope = evidence["scope"]
            self.assertEqual((scope["model"], scope["type"], scope["firmware"], scope["connection"],
                              scope["gripLevelCap"], scope["maxAuthorizedSessionSeconds"]),
                             ("APEX5", 128, "7.0.4.5", 2, 26, 900))
            self.assertEqual((scope["date"], scope["transport"], scope["source"]),
                             ("2026-12-31", "unique wireless receiver", "explicitly selected music-player process tree"))
            self.assertIs(scope["recordedAudio"], False)
            self.assertEqual(scope["evidencePurpose"], "historical acceptance only")
            self.assertEqual(evidence["claims"], {k: False for k in (
                "full900SecondsPhysicallyVerified", "ordinaryWirelessReleaseAuthorized",
                "objectiveRfStopVerified", "objectiveTactileLatencyMeasured",
                "otherDevicesOrSourcesOrFaultStopsVerified")})
            self.assertEqual(len(evidence["runs"]), 2)
            quiet, active = evidence["runs"]
            self.assertEqual((quiet["name"], active["name"]),
                             ("first-page-start-no-output", "second-page-start-music-and-active-stop"))
            for run in (quiet, active):
                self.assertIs(run["explicitPageStart"], True)
                self.assertIs(run["motionVerified"], True)
                self.assertIs(run["profileUnchanged"], True)
                self.assertEqual(run["motionTimeouts"], 0)
                self.assertGreater(run["freshPcmBatches"], 0)
                self.assertGreater(run["processedFrames"], 0)
                self.assertLess(run["motionWindowMs"], run["readyMs"])
                stop = run["stop"]
                self.assertIs(stop["currentSessionMatched"], True)
                self.assertIs(stop["apiAccepted"], True)
                self.assertEqual(stop["state"], "stopped")
                self.assertEqual(stop["remainingBtProcesses"], 0)
                self.assertIs(stop["physicalRfVerified"], False)
                self.assertLess(run["readyMs"], stop["requestAtMs"])
            # Fresh input/audio with no output is not a prior motor clear.
            self.assertEqual((quiet["freshPcmBatches"], quiet["requestedNonzeroBatches"],
                              quiet["successfulNonzeroUsbWrites"]), (1002, 0, 0))
            self.assertEqual(quiet["stop"]["directGripClear"], "no-output")
            self.assertEqual(quiet["stop"]["marker"], "FLYDIGI_GRIP_NO_OUTPUT")
            self.assertIs(quiet["stop"]["terminalOriginalOwnerClearSubmitted"], False)
            self.assertNotIn("clearAtMs", quiet["stop"])
            self.assertIsNone(quiet["postRunUserReport"])
            # Positive active evidence requires NONZERO motor submission, the
            # exact current STOP, then terminal same-owner zero and a distinct
            # post-run subjective report. None is an RF receipt or 900s proof.
            self.assertEqual((active["requestedNonzeroBatches"], active["successfulNonzeroUsbWrites"],
                              active["successfulZeroUsbWrites"]), (1200, 137, 21))
            self.assertTrue(0 < active["motionVerifiedAtMs"] - active["motionWindowMs"] <= 3000)
            self.assertLess(active["readyMs"], active["firstFreshPcmMs"])
            stop = active["stop"]
            self.assertLess(active["firstFreshPcmMs"], stop["requestAtMs"])
            self.assertLessEqual(stop["requestAtMs"], stop["clearAtMs"])
            self.assertLessEqual(stop["clearAtMs"], stop["terminalAtMs"])
            self.assertEqual(stop["directGripRuntime"], "stopped")
            self.assertEqual(stop["directGripClear"], "written")
            self.assertEqual(stop["marker"], "FLYDIGI_GRIP_CLEAR_OK")
            self.assertEqual(stop["terminalMarker"], "FLYDIGI_RECEIVER_STOP physical_rf_verified=no")
            self.assertIs(stop["terminalOriginalOwnerClearSubmitted"], True)
            self.assertEqual(active["postRunUserReport"], {
                "quote": "OK的 这次是正常的", "askedAbout": "normal music-driven vibration and complete stop",
                "musicAndStopConfirmed": True, "method": "user subjective observation", "rfStopMeasurement": False})
            def anonymous(value):
                if isinstance(value, dict):
                    for key, child in value.items():
                        self.assertNotIn(key.casefold(), {"pid", "token", "sessionid", "uid",
                                                         "deviceid", "containerid", "song", "audio", "pcm", "path"})
                        anonymous(child)
                elif isinstance(value, list):
                    for child in value:
                        anonymous(child)
            anonymous(evidence)

        validate(record)
        # A forged/over-broad conclusion must fail even if all other fields
        # remain identical to the already accepted historical record.
        for path, value in (
            (("candidate", "playerSha256"), "0"*64),
            (("scope", "source"), "system audio"),
            (("runs", 1, "motionVerifiedAtMs"), 4000),
            (("runs", 0, "successfulNonzeroUsbWrites"), 1),
            (("runs", 0, "stop", "marker"), "FLYDIGI_GRIP_CLEAR_OK"),
            (("runs", 0, "stop", "terminalOriginalOwnerClearSubmitted"), True),
            (("runs", 0, "postRunUserReport"), record["runs"][1]["postRunUserReport"]),
            (("runs", 1, "successfulNonzeroUsbWrites"), 0),
            (("runs", 1, "stop", "currentSessionMatched"), False),
            (("runs", 1, "stop", "apiAccepted"), False),
            (("runs", 1, "stop", "directGripClear"), "no-output"),
            (("runs", 1, "stop", "clearAtMs"), 12000),
            (("runs", 1, "stop", "terminalAtMs"), 12000),
            (("runs", 1, "stop", "physicalRfVerified"), True),
            (("runs", 1, "stop", "terminalOriginalOwnerClearSubmitted"), False),
            (("runs", 1, "stop", "remainingBtProcesses"), 1),
            (("runs", 1, "postRunUserReport"), None),
            (("runs", 1, "postRunUserReport", "rfStopMeasurement"), True),
            (("claims", "full900SecondsPhysicallyVerified"), True),
            (("claims", "ordinaryWirelessReleaseAuthorized"), True),
        ):
            bad = json.loads(json.dumps(record))
            holder = bad
            for key in path[:-1]:
                holder = holder[key]
            holder[path[-1]] = value
            with self.subTest(path=path), self.assertRaises(AssertionError):
                validate(bad)
        bad = json.loads(json.dumps(record))
        bad["runs"][1]["sessionId"] = "synthetic private identity fixture"
        with self.assertRaises(AssertionError):
            validate(bad)

    def test_rc28_archived_wired_raw_evidence_proves_only_independent_trigger_input_and_restoration(self):
        # Two immutable trigger observations plus six separately authorized
        # digital-group observations on a later exact candidate. Historical
        # aggregates only: NOT authority to enable another raw or DS operation.
        record = json.loads((gate.ROOT / "tests/fixtures/rc28-wired-raw-evidence.json").read_text("utf8"))
        def validate(evidence):
            self.assertEqual(set(evidence), {"schema", "candidate", "scope", "runs", "claims", "digitalCoverage"})
            self.assertEqual(evidence["schema"], "bt-wired-raw-observation-evidence-v1")
            self.assertEqual(evidence["candidate"], {
                "version": "1.3.0-rc.28", "feature": "lab-raw-probe",
                "sourceCommit": "46671aecd04f8647ff7d557592fa27b041411f85",
                "dirty": False, "defaultFeatures": False, "lockedOfflineReproducible": True,
                "engineSha256": "B309638254B1FF3DF36009C2E4CB41BDFB255EFAF683A84B7A7C302A01913763",
                "engineBytes": 2243072, "eligibleForPlayerOrRelease": False})
            self.assertEqual(evidence["scope"], {
                "date": "2026-12-31", "model": "APEX5", "type": 128, "firmware": "7.0.4.5",
                "firmwareEvidence": "strict live INFO gate passed before READY",
                "vidPid": "37D7:2501", "transport": "unique wired USB",
                "interface": "MI_02 COL01 FFA0:0001", "descriptorBytes": [32, 32, 0],
                "observationWindowMs": 6000, "separateExplicitAuthorizationPerRun": True,
                "recordedRawInput": False, "evidencePurpose": "historical acceptance only"})
            self.assertEqual(evidence["claims"], {
                "wiredRawInputStreamObserved": True,
                "wiredIndependentTriggerInputAndFullRangeObserved": True,
                "originalTransportStateVerifiedAfterBothRuns": True,
                **{k: False for k in (
                    "fullButtonsAndAxisMappingVerified", "physicalScanRateMeasured", "wirelessRawVerified",
                    "mechanicalTriggerOutputVerified", "physicalDsAttachOrFeedbackVerified",
                    "physicalLightingVerified", "hardwareOutputAuthorizedByHistory")}})
            self.assertEqual(len(evidence["runs"]), 2)
            first, second = evidence["runs"]
            common = {
                "result": "OK", "stderrBytes": 0, "ready": True,
                "basicButtonsSeen": 0,
                "recovery": {
                    "rawAlreadyEnabled": False, "rawChanged": True,
                    "setWriteSubmitted": True, "setWriteUncertain": False, "setWriteOk": True,
                    "readbackOk": True, "restoreAttempted": True, "restoreWriteAttempted": True,
                    "restoreWriteSubmitted": True, "restoreWriteUncertain": False,
                    "restoreWriteOk": True, "restoreReadbackOk": True, "restoreUncertain": False,
                    "finalStateVerified": True, "sameDeviceStartedAfter": True, "remainingEngineProcesses": 0}}
            # First run never established a trigger action or exit status.
            # Do not turn idle values into either failure or successful trigger verification.
            self.assertEqual(first, {
                **common, "name": "first-raw-stream-only",
                "startedUtc": "2026-12-31T09:19:19.1658184Z",
                "completedUtc": "2026-12-31T09:19:25.5006610Z",
                "reportSha256": "937278C8C940E9D1C9B2BC3F331BB10F76821CA802D032865286B497645F33D2",
                "exitCode": None, "elapsedMs": 6000, "validFrames": 3288, "freshHz": 548.0,
                "leftTriggerChanged": False, "rightTriggerChanged": False,
                "distinctStateSamples": 7, "leftOnlyFrames": 0, "rightOnlyFrames": 0, "bothTriggerFrames": 0,
                "leftTriggerMinMax": [0, 0], "rightTriggerMinMax": [0, 0], "neutralSamples": 1167,
                "axisActiveFrames": [2121, 2121, 1906, 441],
                "userPerformedTriggerSequenceAfterReady": False,
                "userFeedback": "did not have time to operate after READY"})
            # Exact anonymous summaries also forbid adding identities, paths or raw samples.
            # A 6001ms measured loop exit is not a 6001ms accepted observation window.
            self.assertEqual(second, {
                **common, "name": "second-independent-triggers",
                "startedUtc": "2026-12-31T09:23:05.6265620Z",
                "completedUtc": "2026-12-31T09:23:11.9319938Z",
                "reportSha256": "49B3A891F443CADDDE9BFA6E64E0A91E4E08D6C48C33F0AAC53D623F595EA42C",
                "completionSha256": "33BD86547C7FCB663946323EABA4FEEA82935027A1CC7DCACDAA4F6F4A296EA1",
                "exitCode": 0, "elapsedMs": 6001, "validFrames": 3194, "freshHz": 532.2,
                "leftTriggerChanged": True, "rightTriggerChanged": True,
                "distinctStateSamples": 177, "leftOnlyFrames": 827, "rightOnlyFrames": 779, "bothTriggerFrames": 525,
                "leftTriggerMinMax": [0, 255], "rightTriggerMinMax": [0, 255], "neutralSamples": 208,
                "axisActiveFrames": [0, 0, 2029, 2942],
                "userPerformedTriggerSequenceAfterReady": True,
                "userFeedback": "confirmed pressing LT, RT and both in sequence"})
            for run in (first, second):
                self.assertGreater(run["validFrames"], 0)
                self.assertAlmostEqual(run["freshHz"], run["validFrames"] * 1000 / run["elapsedMs"], delta=0.1)
                self.assertLessEqual(run["leftOnlyFrames"] + run["rightOnlyFrames"] + run["bothTriggerFrames"],
                                     run["validFrames"])
            self.assertLess(first["completedUtc"], second["startedUtc"])

            digital = evidence["digitalCoverage"]
            self.assertEqual(set(digital), {"candidate", "sameObservedScope", "runs", "claims"})
            self.assertEqual(digital["candidate"], {
                "version": "1.3.0-rc.28", "feature": "lab-raw-probe",
                "sourceCommit": "926d03d7fece0bcb399c98809fcf28e3a20113a5",
                "dirty": False, "defaultFeatures": False, "lockedOfflineReproducible": True,
                "engineSha256": "C103170C1D41FECED1CF8EAC3D5AAF5A010689660974D4423CF0DB6D4F227982",
                "engineBytes": 2245120, "eligibleForPlayerOrRelease": False})
            self.assertIs(digital["sameObservedScope"], True)
            self.assertEqual(digital["claims"], {
                "observedSingleStandardKeyUnion": 0x3fcf,
                "dpadCorrectGroupConfirmed": True, "stickClicksGroupConfirmed": True,
                "isolatedYObserved": True, "originalTransportStateVerifiedAfterAllSixRuns": True,
                **{k: False for k in (
                    "allPhysicalButtonLabelsIndividuallyVerified", "viewMenuObserved",
                    "fourAxisDirectionsVerified", "preciseAxisCalibrationVerified",
                    "newCandidateTriggerRangeVerified", "physicalDsAttachOrFeedbackVerified",
                    "mechanicalTriggerOutputVerified", "physicalLightingVerified",
                    "wirelessRawVerified", "hardwareOutputAuthorizedByHistory")}})
            # Exact compact oracles: preserve imperfect attempts as well as the
            # rechecks. No raw packets, per-action sequence, identity or timing.
            rows = (
                ("abxy-partial", "2026-12-31T10:01:05.0055641Z", "2026-12-31T10:01:11.2834673Z",
                 "B991F7989EDFAFA6831CE83B34D819609CA7988957AAD98534FCDF3B843C3515",
                 "60F2F24930923908C19C259CC20F2445BC88CB89119C860C0F3A27A7245E21A4",
                 0x000f, 0x0007, 6000, 3284, 547.3, 7, 1510, [0,0,0,0],
                 "y-probably-outside-window"),
                ("y-only-recheck", "2026-12-31T10:02:53.0445567Z", "2026-12-31T10:02:59.2597701Z",
                 "7F6D62F60AE84B7C817DDC5447C2E7FBD16B19F59AE6EDD214AE6E73579DB99B",
                 "C794F394C87F3B17C1AB9F8CDFE6F72B1DD26B0B956A6EE35DA3FF94603A61CE",
                 0x0008, 0x0008, 6001, 3292, 548.5, 4, 1451, [0,0,0,0],
                 "user-reported-y-only-complete-without-timing"),
                ("dpad-initial", "2026-12-31T10:08:41.9558302Z", "2026-12-31T10:08:48.2124138Z",
                 "39317ED093B7857401EB79C500D9EDEAA4EBBB25DCAC1CF710068E40442738E0",
                 "5632B501695D1B0C2094E4620C1F1A7BF812C727084F18DFDD3958B5BB09D0ED",
                 0x3c00, 0x3c00, 6000, 3282, 547.0, 11, 1674, [1250,1250,140,140],
                 "user-reported-wrong-operation"),
                ("dpad-recheck", "2026-12-31T10:09:57.7645005Z", "2026-12-31T10:10:03.9886176Z",
                 "558192219882064DE18E241AEE88646FE165D94D7A461BB931E74B9C5DC9CD85",
                 "5817D6ECFB6D38AADF88A9E83A8CEB6ED69A42807F8BFA83266B86B4C3D88CDF",
                 0x3c00, 0x3c00, 6000, 3285, 547.4, 11, 1889, [1250,1250,0,0],
                 "user-confirmed-up-right-down-left"),
                ("shoulders-and-stick-clicks-partial", "2026-12-31T10:12:40.3813332Z", "2026-12-31T10:12:46.5682609Z",
                 "BAC89890569D350B249E7F97F5591F42899E99276B0E44ED2381768B10DA021D",
                 "7719B4D8097DB68FFCC7D6AC1C63CF8969092EC609F2FBBF03335986BC5FDB81",
                 0x03c0, 0x00c0, 6000, 3291, 548.5, 7, 2533, [272,272,361,361],
                 "user-reported-not-clicking-l3-r3"),
                ("stick-clicks-recheck", "2026-12-31T10:17:39.0303595Z", "2026-12-31T10:17:45.2669920Z",
                 "73351FB1B4087B3EA2D68FAA49CF09DBD6AFE4A7BF1A3D4CC960EBC7C27E0F03",
                 "C4E5E767E03DD2B583CCA7DAE10DB954B235A1444751F8202D861ACAA223E69F",
                 0x0300, 0x0300, 6000, 3261, 543.5, 329, 0, [3261,2990,3188,3261],
                 "user-reported-stick-clicks-group-complete"),
            )
            self.assertEqual(len(digital["runs"]), len(rows))
            union = 0
            prev = second["completedUtc"]
            for observed, row in zip(digital["runs"], rows):
                (name, started, ended, report, completion, requested, seen, elapsed, frames,
                 hz, distinct, neutral, axis_active, user_outcome) = row
                self.assertEqual(observed, {
                    **common, "name": name, "startedUtc": started, "completedUtc": ended,
                    "reportSha256": report, "completionSha256": completion,
                    "requestedButtonMask": requested, "userGroupOutcome": user_outcome,
                    "exitCode": 0, "elapsedMs": elapsed, "validFrames": frames, "freshHz": hz,
                    "basicButtonsSeen": seen, "basicButtonsSingleSeen": seen,
                    "leftTriggerChanged": False, "rightTriggerChanged": False,
                    "distinctStateSamples": distinct, "leftOnlyFrames": 0, "rightOnlyFrames": 0,
                    "bothTriggerFrames": 0, "leftTriggerMinMax": [0, 0], "rightTriggerMinMax": [0, 0],
                    "neutralSamples": neutral, "axisActiveFrames": axis_active,
                    "axisDirectionFramesNegCenterPos": [[0, frames, 0]] * 4})
                self.assertLess(prev, started)
                self.assertLess(started, ended)
                self.assertGreater(frames, 0)
                # elapsedMs truncates the measured duration; freshHz rounds
                # the untruncated ratio to one decimal. Validate that interval.
                self.assertLessEqual(frames * 1000 / (elapsed + 1) - 0.050001, hz)
                self.assertLessEqual(hz, frames * 1000 / elapsed + 0.050001)
                self.assertEqual(seen & ~requested, 0)
                self.assertTrue(all(0 <= a <= frames for a in axis_active))
                union |= seen
                prev = ended
            self.assertEqual(union, digital["claims"]["observedSingleStandardKeyUnion"])
            self.assertEqual(union & 0x0030, 0, "View/Menu not observed")
            self.assertNotEqual(evidence["candidate"]["engineSha256"], digital["candidate"]["engineSha256"])

        with patch.object(gate.subprocess, "run") as run:
            validate(record)
            for path, value in (
                (("candidate", "sourceCommit"), "0"*40),
                (("candidate", "engineSha256"), "0"*64),
                (("candidate", "eligibleForPlayerOrRelease"), True),
                (("scope", "firmware"), "7.0.4.6"),
                (("scope", "transport"), "wireless receiver"),
                (("scope", "observationWindowMs"), 12000),
                (("scope", "separateExplicitAuthorizationPerRun"), False),
                (("runs", 0, "exitCode"), 0),
                (("runs", 0, "userPerformedTriggerSequenceAfterReady"), True),
                (("runs", 1, "leftOnlyFrames"), 0),
                (("runs", 1, "rightOnlyFrames"), 0),
                (("runs", 1, "bothTriggerFrames"), 0),
                (("runs", 1, "rightTriggerMinMax"), [0, 0]),
                (("runs", 1, "reportSha256"), "0"*64),
                (("runs", 1, "exitCode"), None),
                (("runs", 1, "userPerformedTriggerSequenceAfterReady"), False),
                (("runs", 1, "recovery", "restoreUncertain"), True),
                (("runs", 1, "recovery", "finalStateVerified"), False),
                (("runs", 1, "recovery", "remainingEngineProcesses"), 1),
                (("claims", "fullButtonsAndAxisMappingVerified"), True),
                (("claims", "wirelessRawVerified"), True),
                (("claims", "mechanicalTriggerOutputVerified"), True),
                (("claims", "physicalDsAttachOrFeedbackVerified"), True),
                (("claims", "hardwareOutputAuthorizedByHistory"), True),
                (("runs", 1, "containerId"), "synthetic private identifier"),
                (("runs", 1, "rawSamples"), [1, 2, 3]),
                (("runs", 1, "basicButtonsSingleSeen"), 0x3fff),
                (("runs", 1, "axisDirectionFramesNegCenterPos"), [[1, 3192, 1]] * 4),
                (("digitalCoverage", "candidate", "engineSha256"), "0"*64),
                (("digitalCoverage", "candidate", "sourceCommit"), "0"*40),
                (("digitalCoverage", "sameObservedScope"), False),
                (("digitalCoverage", "runs", 0, "basicButtonsSingleSeen"), 0x000f),
                (("digitalCoverage", "runs", 0, "userGroupOutcome"), "all-keys-confirmed"),
                (("digitalCoverage", "runs", 1, "basicButtonsSingleSeen"), 0),
                (("digitalCoverage", "runs", 2, "userGroupOutcome"), "user-confirmed-up-right-down-left"),
                (("digitalCoverage", "runs", 3, "exitCode"), None),
                (("digitalCoverage", "runs", 4, "basicButtonsSingleSeen"), 0x03c0),
                (("digitalCoverage", "runs", 5, "recovery", "restoreUncertain"), True),
                (("digitalCoverage", "runs", 5, "recovery", "finalStateVerified"), False),
                (("digitalCoverage", "runs", 5, "recovery", "remainingEngineProcesses"), 1),
                (("digitalCoverage", "runs", 5, "axisDirectionFramesNegCenterPos"), [[1,3260,0]]*4),
                (("digitalCoverage", "runs", 5, "leftTriggerMinMax"), [0,255]),
                (("digitalCoverage", "runs", 5, "rawSamples"), [0,1]),
                (("digitalCoverage", "runs", 5, "containerId"), "synthetic private identity"),
                (("digitalCoverage", "claims", "observedSingleStandardKeyUnion"), 0x3fff),
                (("digitalCoverage", "claims", "allPhysicalButtonLabelsIndividuallyVerified"), True),
                (("digitalCoverage", "claims", "newCandidateTriggerRangeVerified"), True),
                (("digitalCoverage", "claims", "fourAxisDirectionsVerified"), True),
                (("digitalCoverage", "claims", "physicalDsAttachOrFeedbackVerified"), True),
                (("digitalCoverage", "claims", "hardwareOutputAuthorizedByHistory"), True),
            ):
                bad = json.loads(json.dumps(record))
                holder = bad
                for key in path[:-1]:
                    holder = holder[key]
                holder[path[-1]] = value
                with self.subTest(path=path), self.assertRaises(AssertionError):
                    validate(bad)
            run.assert_not_called()

    def test_linked_flydigi_driverless_requires_pinned_dll_nine_oracles_and_terminal_cleanup(self):
        marker = gate.DS_DRIVERLESS_MARKER
        stage = ("FLYDIGI_MOCK_STAGE_CHECKS exact_asb=9 held_stale=true fresh_disconnect=true "
                 "terminal_polls=3 native_feedback_roles=verified_fake zero_barriers=verified_fake "
                 "raw_lifecycle=verified_fake typed_stale=verified_fake")
        cleanup = gate.DS_DRIVERLESS_CLEANUP
        neutral = "FLYDIGI_DS_NEUTRAL_BARRIER disarmed_confirmations=3 require_ack_before_arm=true hardware_output=false"
        good = "\n".join((neutral,marker,stage,cleanup))
        with contextlib.redirect_stdout(io.StringIO()):
            for variant in gate.DS_DRIVERLESS_SUITES:
                self.assertEqual(gate.verify_driverless_ds(good,variant),(3,3))
                self.assertEqual(gate.verify_driverless_ds(good.replace("\n","\r\n"),variant),(3,3))
                self.assertEqual(gate.verify_driverless_ds(good.replace("disarmed_confirmations=3",
                                                                       "disarmed_confirmations=4"),variant),(3,4))
            for bad in (good.replace("hardware_output=false","hardware_output=true"),
                        good.replace("stale_feedback_revoked=true","stale_feedback_revoked=false"),
                        good.replace("exact_asb=9","exact_asb=8"),
                        good.replace("terminal_polls=3","terminal_polls=2"),
                        good.replace("fresh_disconnect=true","fresh_disconnect=false"),
                        good.replace("raw_lifecycle=verified_fake","raw_lifecycle=unknown"),
                        good.replace(" typed_stale=verified_fake",""),
                        good.replace("typed_stale=verified_fake","typed_stale=hardware_verified"),
                        good.replace("typed_stale=verified_fake","typed_stale=verified_fake typed_stale=unknown"),
                        good.replace("attach=false","attach=true"), good.replace(cleanup,""),
                        good.replace(neutral,""), good.replace("disarmed_confirmations=3","disarmed_confirmations=2"),
                        good.replace("require_ack_before_arm=true","require_ack_before_arm=false"),
                        good+"\n"+neutral, good+"\n"+marker, good+"\n"+stage,
                        cleanup+"\n"+marker+"\n"+stage+"\n"+neutral,
                        "\n".join((marker,stage,neutral,cleanup)),
                        "\n".join((neutral,marker,cleanup,stage)),
                        good+"\n"+cleanup, good+"\nextra output after cleanup",
                        "untrusted prefix\n"+good, "prefix "+good, good+"\x0b", good.replace("\n","\r"), good+"\r",
                        good.replace("terminal_polls=3","terminal_polls=+3"),
                        good.replace("terminal_polls=3","terminal_polls=4294967296"),
                        good.replace("terminal_polls=3","terminal_polls=٣"),
                        good.replace("disarmed_confirmations=3","disarmed_confirmations=4294967296")):
                with self.assertRaisesRegex(ValueError,"driverless DS evidence"):
                    gate.verify_driverless_ds(bad,"ordinary")
            # Exercise the exact subprocess byte path too: universal
            # newline conversion must not make a bare CR report acceptable.
            actual = gate.run([sys.executable, "-c",
                               "import sys;sys.stdout.buffer.write(" + repr(good.replace("\n","\r").encode("utf-8")) + ")"],
                              preserve_stdout_line_endings=True)
            self.assertEqual(actual,good.replace("\n","\r"))
            with self.assertRaisesRegex(ValueError,"driverless DS evidence"):
                gate.verify_driverless_ds(actual,"ordinary")
        # Reject unrelated library bytes before even launching the inert CLI.
        with tempfile.TemporaryDirectory() as tmp:
            pad, eng, dll, report = (Path(tmp)/name for name in ("pad.exe","engine.exe","libVIIPER.dll","report.json"))
            for file in (pad,eng,dll):
                file.write_bytes(b"inert fixture, never executable")
            with patch.object(gate,"run") as probe:
                with self.assertRaisesRegex(ValueError,"pinned"):
                    gate.driverless_ds(pad,eng,dll,"ordinary",report)
                probe.assert_not_called()
                self.assertFalse(report.exists())
            # Exercise the actual report writer using a pinned *inert* fixture
            # digest and mocked child output, not the real DLL or executable.
            pinned = hashlib.sha256(dll.read_bytes()).hexdigest()
            with patch.object(gate, "VIIPER_DRIVERLESS_SHA", pinned), contextlib.redirect_stdout(io.StringIO()):
                with patch.object(gate,"run",return_value=good+"\nlate diagnostic"):
                    with self.assertRaisesRegex(ValueError,"driverless DS evidence"):
                        gate.driverless_ds(pad,eng,dll,"ordinary",report)
                    self.assertFalse(report.exists())
                with patch.object(gate,"run",return_value=good) as probe:
                    gate.driverless_ds(pad,eng,dll,"ordinary",report)
                    probe.assert_called_once_with([str(pad.resolve()), "--flydigi-ds-mock-loopback", str(dll.resolve()), str(eng.resolve()), "--confirm-driverless-software-loopback"], timeout=25, preserve_stdout_line_endings=True)
                value=json.loads(report.read_text("utf8"))
                self.assertIs(value["strictOrderedStdout"], True)
                self.assertIs(value["explicitTypedStaleObserved"], True)
                self.assertIs(value["attach"], False)
                self.assertIs(value["hardwareOutput"], False)
                self.assertEqual(value["sha256"], {key:hashlib.sha256(file.read_bytes()).hexdigest()
                    for key,file in (("padlink",pad),("engine",eng),("viiper",dll))})

    def test_packaged_browser_evidence_is_bound_to_file_and_complete(self):
        with tempfile.TemporaryDirectory() as tmp:
            p, r = Path(tmp) / "player", Path(tmp) / "report"
            p.write_bytes(b"fixture")
            cases = sorted({t for c in gate.CONTRACT["contracts"] for t in c["mustPass"].get("browser", [])})
            report = {"exe_sha256": hashlib.sha256(p.read_bytes()).hexdigest(), "summary": "PASS", "issues": [],
                      "variant":"ordinary","isolated_no_device":True,
                      "checks": [{"name": n, "pass": True} for n in cases]}
            r.write_text(json.dumps(report))
            with contextlib.redirect_stdout(io.StringIO()):
                gate.verify_browser(r, p)
            p.write_bytes(b"other")
            with self.assertRaisesRegex(ValueError, "different launcher"):
                gate.verify_browser(r, p)
            p.write_bytes(b"fixture")
            report["checks"].pop()
            r.write_text(json.dumps(report))
            with self.assertRaisesRegex(ValueError, "missing/ignored"):
                gate.verify_browser(r, p)

    def test_production_probe_gate_demands_explicit_rejection_not_just_exit_failure(self):
        import subprocess
        exe = self.nonraw_fixture()
        pulse = [str(exe.resolve()), "--flydigi-receiver-grip-probe-v1", "--software-self-test"]
        continuous = [str(exe.resolve()), "--flydigi-receiver-grip-v1", "--software-self-test"]
        host = [str(exe.resolve()), gate.HOST_FIXTURE_CMD]
        diagnostic = [str(exe.resolve()), gate.PROCESS_DIAGNOSTIC_CMD]
        daily = [str(exe.resolve()), gate.DAILY_CMD]
        for code, err in ((0, "wireless grip validation is disabled in production"), (1, "invalid path"),
                          (1, "configuration error")):
            with patch.object(gate.subprocess, "run", return_value=subprocess.CompletedProcess(pulse, code, "", err)) as run:
                with self.assertRaisesRegex(ValueError, "release engine did not explicitly reject"):
                    gate.production_engine(exe)
                self.assertEqual(run.call_args.args[0], pulse)
        pulse_refusal = subprocess.CompletedProcess(pulse, 1, "", "Wireless grip validation is disabled in production")
        continuous_refusal = subprocess.CompletedProcess(continuous, 1, "", "Wireless continuous validation is disabled in production")
        # Correct old-entry behavior is not permission to miss the new continuous entry.
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, subprocess.CompletedProcess(
                continuous, 0, "", "Wireless continuous validation is disabled in production")]):
            with self.assertRaisesRegex(ValueError, "--flydigi-receiver-grip-v1"):
                gate.production_engine(exe)
        host_refusal = subprocess.CompletedProcess(host, 1, "", "Wireless host IPC software fixture is disabled in production")
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal,
                          subprocess.CompletedProcess(host, 1, "", "invalid arguments")]):
            with self.assertRaisesRegex(ValueError, gate.HOST_FIXTURE_CMD):
                gate.production_engine(exe)
        diag_refusal = subprocess.CompletedProcess(diagnostic, 1, "", "Flydigi process capture diagnostic is disabled in production")
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal,
                          subprocess.CompletedProcess(diagnostic, 1, "", "invalid arguments")]):
            with self.assertRaisesRegex(ValueError, gate.PROCESS_DIAGNOSTIC_CMD):
                gate.production_engine(exe)
        daily_refusal = subprocess.CompletedProcess(daily, 1, "", gate.DAILY_REFUSAL)
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal, diag_refusal,
                          subprocess.CompletedProcess(daily, 1, "", "Usage:")]):
            with self.assertRaisesRegex(ValueError, gate.DAILY_CMD):
                gate.production_engine(exe)
        with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal,
                          diag_refusal, daily_refusal]) as run:
            gate.production_engine(exe)
            self.assertEqual([call.args[0] for call in run.call_args_list], [pulse, continuous, host, diagnostic, daily])
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / "daily.exe"
            exe.write_bytes(inert_nonraw_engine(gate.DAILY_MARKER))
            with patch.object(gate.subprocess, "run", side_effect=[pulse_refusal, continuous_refusal, host_refusal, diag_refusal,
                              subprocess.CompletedProcess([], 1, "", "Usage: " + gate.DAILY_CMD)]):
                gate.daily_engine(exe)
            with self.assertRaisesRegex(ValueError, "ordinary engine advertises"):
                gate.production_engine(exe)
            exe.write_bytes(inert_nonraw_engine(gate.DAILY_MARKER,gate.RECEIVER_VALIDATION_MARKER))
            with self.assertRaisesRegex(ValueError, "exclusive runtime marker"):
                gate.daily_engine(exe)
            with self.assertRaisesRegex(ValueError, "advertises daily output"):
                gate.lab_engine(exe)

    def test_lab_runtime_must_explicitly_report_software_only(self):
        import subprocess
        exe = self.nonraw_fixture(b"def test_lab_runtime")
        pulse = subprocess.CompletedProcess([], 0, "receiver_lab_selftest=passed hardware=false\n", "")
        invalid = subprocess.CompletedProcess([], 0, "receiver_continuous_selftest=passed hardware=true\n", "")
        dynamic = "receiver_dynamic_process_pcm_selftest=passed hardware=false fresh_batches=1051 processed_frames=463491 nonzero_changes=207 distinct=79 span_ms=10460 max_gap_ms=80\n"
        zero = "receiver_zero_position_process_pcm_selftest=passed hardware=false fresh_batches=2997 processed_frames=1321677 nonzero_changes=592 distinct=89 span_ms=29960 max_gap_ms=80\n"
        silence = "receiver_zero_position_silence_process_pcm_selftest=passed hardware=false fresh_batches=2997 processed_frames=1321677 nonzero_changes=553 distinct=83 span_ms=29960 max_gap_ms=80\n"
        quiet = "receiver_zero_position_silence_evidence hardware=false quiet_batches=200 late_changes=175 quiet_zero=1 final_zero=1\n"
        daily = "receiver_daily_virtual_fifteen_minute_selftest=passed hardware=false nonzero_writes=12750 max_level=26 hard_deadline_secs=900 terminal_zero=1\n"
        refusal = subprocess.CompletedProcess([], 1, "", gate.DAILY_REFUSAL)
        terminal = "receiver_terminal_stop_race_selftest=passed hardware=false zero_priority=true fault_preserved=true\n"
        good = subprocess.CompletedProcess([], 0, dynamic + zero + silence + quiet + daily + terminal + "receiver_continuous_selftest=passed hardware=false\n", "")
        no_consent = subprocess.CompletedProcess([], 1, "", "Usage:")
        no_identity = subprocess.CompletedProcess([], 1, "", "FLYDIGI_PROCESS_CAPTURE_IDENTITY")
        with patch.object(gate, "RECEIVER_VALIDATION_MARKER", b"def test_lab_runtime"):
            with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, invalid]):
                with self.assertRaisesRegex(ValueError, "software-only runtime did not pass"):
                    gate.lab_engine(exe)
            with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, good, no_consent, no_identity]) as run:
                gate.lab_engine(exe)
                self.assertEqual([c.args[0][1:] for c in run.call_args_list],
                                 [[gate.DAILY_CMD], ["--flydigi-receiver-grip-probe-v1", "--software-self-test"],
                                  ["--flydigi-receiver-grip-v1", "--software-self-test"],
                                  [gate.PROCESS_DIAGNOSTIC_CMD],
                                  [gate.PROCESS_DIAGNOSTIC_CMD, "invalid", "--confirm-process-metadata-only"]])
            with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, good, no_consent,
                              subprocess.CompletedProcess([], 0, "", "")]):
                with self.assertRaisesRegex(ValueError, "did not reject"):
                    gate.lab_engine(exe)
            for wrong in (daily.replace("max_level=26", "max_level=64"), daily.replace("terminal_zero=1", "terminal_zero=0"),
                          daily.replace("hard_deadline_secs=900", "hard_deadline_secs=1800"), daily.replace("nonzero_writes=12750", "nonzero_writes=1")):
                invalid_daily = subprocess.CompletedProcess([], 0, good.stdout.replace(daily, wrong), "")
                with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, invalid_daily]):
                    with self.assertRaisesRegex(ValueError, "daily model lacks"):
                        gate.lab_engine(exe)
            for wrong in ("", terminal.replace("zero_priority=true", "zero_priority=false"),
                          terminal.replace("fault_preserved=true", "fault_preserved=false"),
                          terminal.replace("hardware=false", "hardware=true"), terminal + terminal):
                invalid_terminal = subprocess.CompletedProcess([], 0, good.stdout.replace(terminal, wrong), "")
                with patch.object(gate.subprocess, "run", side_effect=[refusal, pulse, invalid_terminal]):
                    with self.assertRaisesRegex(ValueError, "stop race lacks"):
                        gate.lab_engine(exe)
        baseline = dynamic + zero + silence + quiet
        gate.verify_dynamic_evidence(baseline)
        for wrong in (dynamic, zero, dynamic + zero, baseline.replace(zero, zero.replace("hardware=false", "hardware=true")),
                      baseline.replace(zero, zero.replace("span_ms=29960", "span_ms=1000")),
                      baseline.replace(zero, zero.replace("max_gap_ms=80", "max_gap_ms=900")),
                      baseline.replace(zero, zero.replace("nonzero_changes=592", "nonzero_changes=0")),
                      baseline.replace(quiet, ""), baseline.replace("quiet_batches=200", "quiet_batches=0"),
                      baseline.replace("late_changes=175", "late_changes=1"),
                      baseline.replace("quiet_zero=1", "quiet_zero=0"), baseline.replace("final_zero=1", "final_zero=0")):
            with self.assertRaisesRegex(ValueError, "software scenarios|starved|quiet-window"):
                gate.verify_dynamic_evidence(wrong)
        with patch.object(gate, "RECEIVER_VALIDATION_MARKER", b"def test_lab_runtime"):
            with self.assertRaisesRegex(ValueError, "ordinary engine advertises"):
                gate.production_engine(exe)

    def test_real_host_fixture_requires_exact_executed_case_and_distinct_engine_evidence(self):
        ok = f"test {gate.HOST_FIXTURE_TEST} ... ok\n"
        normal = "FLYDIGI_RECEIVER_HOST_IPC_TEST mode=normal hardware=false synthetic_nonzero=8 synthetic_zero=1 lease_revoked=no terminal_zero=1 same_owner=true\n"
        failure = "FLYDIGI_RECEIVER_HOST_IPC_TEST mode=failure hardware=false synthetic_nonzero=8 synthetic_zero=1 lease_revoked=yes terminal_zero=1 same_owner=true\n"
        with contextlib.redirect_stdout(io.StringIO()):
            gate.verify_host_evidence(ok + normal + failure)
            gate.verify_host_evidence(ok + normal.replace("synthetic_zero=1","synthetic_zero=2") + failure)
            for wrong in (ok + normal, ok + normal + normal, ok + normal + failure.replace("yes", "no"),
                          ok + normal + failure.replace("hardware=false", "hardware=true"),
                          ok + normal + failure.replace("synthetic_zero=1", "synthetic_zero=0"),
                          ok + normal + failure.replace("synthetic_zero=1", "synthetic_zero=9"),
                          ok + normal + failure.replace("terminal_zero=1", "terminal_zero=0"),
                          ok + normal + failure.replace("same_owner=true", "same_owner=false")):
                with self.assertRaisesRegex(ValueError, "terminal revocation evidence"):
                    gate.verify_host_evidence(wrong)
            with self.assertRaisesRegex(ValueError, "missing/ignored"):
                gate.verify_host_evidence(ok.replace("... ok", "... ignored") + normal + failure)
            daily_ok = f"test {gate.DAILY_HOST_TEST} ... ok\n"
            daily_reports = normal.replace("mode=normal", "mode=daily-normal") + failure.replace("mode=failure", "mode=daily-failure")
            gate.verify_host_evidence(daily_ok + daily_reports, True)
            with self.assertRaisesRegex(ValueError, "terminal revocation"):
                gate.verify_host_evidence(daily_ok + normal + failure, True)

    @unittest.skipUnless(os.name == "nt", "Windows packaging producer and verifier")
    def test_padlink_manifest_is_actual_source_build_and_rejects_foreign_or_changed_bytes(self):
        # Exercise the PowerShell producer/consumer, never execute the inert
        # fixture. The final candidate CI independently rebuilds and inspects
        # the actual PE even when an unrelated EXE exists beside the DLL.
        shell = shutil.which("pwsh") or shutil.which("powershell")
        self.assertIsNotNone(shell)
        with tempfile.TemporaryDirectory(prefix="padlink-provenance-") as tmp:
            root = Path(tmp)
            binary = root / "padlink/target/release/padlink.exe"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"source-built inert fixture, never executable")
            script = """$ErrorActionPreference='Stop'
. $env:BTH_PADLINK_HELPER
$ProjectRoot=$env:BTH_PADLINK_FIXTURE
function Build-RustProgram([string]$Project,[string]$Target,[string[]]$Extra=@(),[string]$TargetDir) {
    if ($Project -cne 'padlink' -or $Extra.Count) { throw 'Unexpected fixture build options.' }
    New-Item -ItemType Directory -Path $Target -Force | Out-Null
}
# Real no-Git source state; the archive producer does not claim any HEAD.
$archive=Join-Path $ProjectRoot 'archive'
Build-PadLink $archive
$state=Get-BuildSourceState
$archiveInfo=Confirm-PadLinkBuild $archive $state
if ($null -ne $archiveInfo.commit -or $null -ne $archiveInfo.dirty) { throw 'Archive claims Git identity.' }
# Mock only the source snapshot and compilation. The real copy, digest,
# manifest writer and verifier remain unchanged.
$script:sourceFixture=@{Commit=('a'*40);Dirty=$false}
function Get-BuildSourceState { return $script:sourceFixture }
$dest=Join-Path $ProjectRoot 'fresh'
Build-PadLink $dest
$built=Confirm-PadLinkBuild $dest $sourceFixture
if ($built.commit -cne $sourceFixture.Commit -or $built.feature -cne 'default' -or
    $built.sha256 -ne (Get-FileHash -LiteralPath (Join-Path $ProjectRoot 'padlink/target/release/padlink.exe')).Hash) {
    throw 'Rebuilt source proof mismatch.'
}
$manifest=Join-Path $dest 'padlink-build-info.json'
$exe=Join-Path $dest 'KunpengBridge.Preview.exe'
$good=Get-Content -LiteralPath $manifest -Raw
function Reject([string]$case,[string]$expected) {
    $failure=$null
    try { $null=Confirm-PadLinkBuild $dest $sourceFixture }
    catch { $failure=$_.Exception.Message }
    if (!$failure -or !$failure.Contains($expected)) { throw "Unexpected acceptance/error for $case : $failure" }
    Write-Output "REJECT $case"
}
$invalid=[ordered]@{commit=('b'*40);dirty=$true;version='0.0.1';feature='foreign';executable='../old.exe';sha256=('0'*64);bytes=1;component='other'}
foreach ($entry in $invalid.GetEnumerator()) {
    $bad=$good|ConvertFrom-Json
    $bad.($entry.Key)=$entry.Value
    $bad|ConvertTo-Json|Set-Content -LiteralPath $manifest -Encoding utf8
    Reject $entry.Key 'manifest does not match'
}
$bad=$good|ConvertFrom-Json
$bad.PSObject.Properties.Remove('dirty')
$bad|ConvertTo-Json|Set-Content -LiteralPath $manifest -Encoding utf8
Reject 'incomplete' 'Incomplete PadLink'
Set-Content -LiteralPath $manifest -Value $good -Encoding utf8
[IO.File]::WriteAllBytes($exe,[Text.Encoding]::UTF8.GetBytes('foreign inert bytes'))
Reject 'foreign-bytes' 'manifest does not match'
Remove-Item -LiteralPath $manifest
Reject 'missing' 'Missing PadLink'
"""
            result = subprocess.run(
                [shell, "-NoProfile", "-NonInteractive", "-Command", script],
                env={**os.environ, "BTH_PADLINK_HELPER": str(gate.ROOT / "tools/cargo.ps1"),
                     "BTH_PADLINK_FIXTURE": str(root)},
                capture_output=True, encoding="utf-8", errors="replace", timeout=45)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            for case in ("commit", "dirty", "version", "feature", "executable", "sha256",
                         "bytes", "component", "incomplete", "foreign-bytes", "missing"):
                self.assertIn(f"REJECT {case}", result.stdout)

    def test_ordinary_http_gate_sends_no_target_and_rejects_exposed_route(self):
        from urllib.error import HTTPError
        class Response(io.BytesIO):
            status = 200
        class Local:
            def __init__(self, exposed=None):
                self.paths = []
                self.exposed = exposed
            def open(self, req, timeout):
                self.paths.append(req.full_url)
                assert req.full_url.startswith("http://127.0.0.1:9876/api/")
                if req.get_method() == "GET":
                    assert req.full_url.endswith("/session")
                    return Response(b'{"state":"stopped"}')
                assert req.get_method() == "POST" and req.data == b"{}"
                if req.full_url.endswith(self.exposed or "/unreachable"):
                    return Response(b'{}')
                raise HTTPError(req.full_url, 404, "synthetic", {}, None)
        good = Local()
        launch.verify_production_routes(good, "http://127.0.0.1:9876", "synthetic")
        self.assertEqual([s.rsplit("/", 1)[-1] for s in good.paths],
                         ["session", "prepare", "start", "cancel", "session"])
        with self.assertRaisesRegex(RuntimeError, "exposes wireless validation start"):
            launch.verify_production_routes(Local("/start"), "http://127.0.0.1:9876", "synthetic")

    def test_startup_inspection_timeout_propagates_without_retry(self):
        # Isolated dummy response/process/socket; no real launcher or port.
        # A browser timeout is an OSError, but occurs after a good GET.
        with tempfile.TemporaryDirectory() as tmp:
            data = Path(tmp)
            (data / "api-token.txt").write_text("synthetic", encoding="utf8")
            proc = MagicMock()
            proc.poll.return_value = None
            opener = MagicMock()
            response = opener.open.return_value.__enter__.return_value
            response.status = 200
            response.read.return_value = b"<title>BT-Haptics"
            sock = MagicMock()
            sock.__enter__.return_value.getsockname.return_value = ("127.0.0.1", 1234)
            inspect = MagicMock(side_effect=TimeoutError("specific isolated browser condition"))
            with patch.object(launch, "require_idle"), patch.object(launch, "check_label"), \
                 patch.object(launch.tempfile, "TemporaryDirectory", return_value=contextlib.nullcontext(tmp)), \
                 patch.object(launch.socket, "socket", return_value=sock), \
                 patch.object(launch.urllib.request, "build_opener", return_value=opener), \
                 patch.object(launch.subprocess, "CREATE_NO_WINDOW", 0, create=True), \
                 patch.object(launch.subprocess, "Popen", return_value=proc), \
                 contextlib.redirect_stdout(io.StringIO()):
                with self.assertRaisesRegex(TimeoutError, "specific isolated browser condition"):
                    launch.smoke(Path("inert.exe"), inspection=inspect)
            opener.open.assert_called_once_with("http://127.0.0.1:1234/release/", timeout=1)
            inspect.assert_called_once_with(opener, "http://127.0.0.1:1234", "synthetic")
            proc.terminate.assert_called_once()
            proc.wait.assert_called_once_with(timeout=4)

    def test_readonly_low_label_blocks_without_any_attempt_to_repair(self):
        with patch.object(launch, "integrity", return_value=4096), self.assertRaisesRegex(ValueError, "os error 5"):
            launch.check_label(Path("fixture"))


if __name__ == "__main__":
    # Keep only the actual passed unittest lines on stdout. The source gate
    # checks the exact packaging regression name, not a skipped test or count.
    unittest.main(testRunner=unittest.TextTestRunner(stream=sys.stdout, verbosity=2, buffer=True))
