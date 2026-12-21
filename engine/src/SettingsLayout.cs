// SPDX-License-Identifier: GPL-3.0-only
namespace KP70Studio.Core;

// Shared ABI. All offsets and strides are bytes, all words are little-endian i32.
// Cargo reads this table at build time. Keep one decimal constant per line.
internal static class SettingsLayout
{
    internal const int SHOULDER = 0;
    internal const int GRIP = 4;
    internal const int TRIGGER = 8;
    internal const int BASE = 12;
    internal const int START = 16;
    internal const int FREQUENCY = 20;
    internal const int MIX = 24;
    internal const int SHOULDER_PRESS = 28;
    internal const int TRIGGER_PRESS = 32;
    internal const int CHANNEL_BASE = 36;
    internal const int CHANNEL_STRIDE = 44;
    internal const int CHANNEL_COUNT = 6;
    internal const int BAND_COUNT = 7;
    internal const int GAIN = 0;
    internal const int SENSITIVITY = 4;
    internal const int THRESHOLD = 8;
    internal const int CUSTOM = 12;
    internal const int BANDS = 16;
    internal const int PRESS_ONLY = 300;
    internal const int RESISTANCE = 324;
    internal const int KICK = 332;
    internal const int TRIGGER_START = 340;
    internal const int TRIGGER_FREQUENCY = 348;
    internal const int DIALOGUE = 356;
    internal const int SOUND_FLAGS = 360;
    internal const int CURVE_BASE = 364;
    internal const int CURVE_STRIDE = 196;
    internal const int CURVE_LIMIT = 24;
    internal const int XBOX_SHORTCUT = 1540;
    internal const int PLAYBACK_GENERATION = 1544;
    internal const int PLAYBACK_GAIN = 1548;
    internal const int SETTINGS_SIZE = 1552;
}
