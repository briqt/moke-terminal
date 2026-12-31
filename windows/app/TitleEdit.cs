// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

#nullable enable
using System.Text.Json;

namespace MokeTerminal;

/// <summary>What the title editor starts from and what it saves. Neither has the remote session, which stays in front.</summary>
internal readonly record struct TitleEdit(string Own, string Automatic)
{
    internal static TitleEdit Of(JsonElement state) => new(state.Str("userTitle"), state.Str("automaticTitle"));

    internal string Text => Own.Length > 0 ? Own : Automatic;

    /// <summary>The title to save, or null to leave it alone. A blank one restores the automatic title.</summary>
    internal string? Save(string text) => text.Trim() is var title && title == Text ? null : title;
}
