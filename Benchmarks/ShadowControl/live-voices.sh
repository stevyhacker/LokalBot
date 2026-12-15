#!/bin/bash
set -euo pipefail
dir=${1:-Local/ShadowControlBench/audio}
mkdir -p "$dir"
for voice in Samantha Karen; do
    for name in approve cancel show on off read colors change interrupt refuse ignored refuseedit point answer select clear start end make question all sample shorter previous next pages compose; do
        case "$name" in
            approve) text="Insert the draft." ;;
            refuseedit) text="Do not insert the draft." ;;
            point) text="Show me Northwind." ;;
            answer) text="Insert that." ;;
            cancel) text="Cancel draft." ;;
            show) text="Show bold." ;;
            on) text="Turn it on." ;;
            off) text="Turn it off." ;;
            read) text="What is the project name on my screen?" ;;
            colors) text="What color is the large shape?" ;;
            change) text="What changed on screen?" ;;
            interrupt) text="Stop listening." ;;
            refuse) text="Do not confirm insert." ;;
            ignored) text="Yes." ;;
            select) text="Select Northwind." ;;
            clear) text="Clear the selection." ;;
            start) text="Move to the start." ;;
            end) text="Move to the end." ;;
            make) text="Make this bold." ;;
            question) text="What color is it now?" ;;
            all) text="Select all." ;;
            sample) text="Insert Northwind is ready for review." ;;
            shorter) text="Make it shorter." ;;
            pages) text="Insert Northwind engineering recommends additional preparation before releasing the experimental collaboration features. Everyone reviewing these materials should document unresolved accessibility questions and share recommendations with the design team tomorrow." ;;
            compose) text="Write a reply to this invitation." ;;
            previous) text="Previous page." ;;
            next) text="Next page." ;;
        esac
        /usr/bin/say -v "$voice" -o "$dir/$voice-live-$name.wav" --data-format=LEI16@16000 "$text"
    done
done
