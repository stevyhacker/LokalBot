GUIDE = "https://www.lokalbot.com/hermes?utm_source=hermes&utm_medium=plugin&utm_campaign=meeting_recall&utm_content="
PROMPT = "Use LokalBot to check the Orders API meeting. Did we agree to replace ETA? Cite where the decision changed."
PREVIEW = f"""Synthetic preview · Orders API delivery window
{PROMPT}

No. Keep ETA in v2. Add an optional delivery window and omit it when unknown.

00:56 Maya proposes replacing ETA in v3.
01:59 Maya reverses course. “ETA stays exactly as it is”
02:15 Daniel confirms. “Optional, left out when it's unknown, ETA unchanged, and we stay on version two.”

This example used no library data. Run /lokalbot setup to try a live search.
[Set up LokalBot]({GUIDE}demo)"""
