// SPDX-License-Identifier: GPL-3.0-only
import test from "node:test";
import assert from "node:assert/strict";
import { triggerPresetModeError } from "../../src/BT-Haptics.Web/wwwroot/trigger-tuning.js";

test("trigger presets reject continuous mode and mismatched saved presets", () => {
  assert.match(triggerPresetModeError("rhythm", { audioResponse: "continuous" }, []), /连续模式/);
  assert.match(triggerPresetModeError("balanced", { audioResponse: "continuous" }, []), /连续模式/);
  assert.equal(triggerPresetModeError("rhythm", { audioResponse: "rhythm" }, []), null);
  assert.equal(triggerPresetModeError("balanced", { audioResponse: "adaptive" }, []), null);

  const presets = [
    { name: "节奏", settings: { audioResponse: "rhythm" } },
    { name: "自适应", settings: { audioResponse: "adaptive" } },
    { name: "旧预设", settings: {} }
  ];
  assert.match(triggerPresetModeError("preset-0", { audioResponse: "adaptive" }, presets), /节奏模式/);
  assert.equal(triggerPresetModeError("preset-1", { audioResponse: "adaptive" }, presets), null);
  assert.match(triggerPresetModeError("preset-2", { audioResponse: "rhythm" }, presets), /连续模式/);
  assert.match(triggerPresetModeError("preset-9", { audioResponse: "rhythm" }, presets), /找不到/);
});
