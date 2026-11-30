import Foundation

public enum ReviewDeskSampleFixture {
    public static let demoDocumentID = "8c2f41a0-7d1e-4b3a-9c52-1a2b3c4d5e01"
    public static let demoRevisionHash = "4f8a9c12e3b45d67890123456789abcdef0123456789abcdef0123456789abcd"
    public static let demoPriorRevisionHash = "1a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7f809"
    public static let demoFollowUpID = "9d3e52b1-8e2f-4c4b-ad63-2b3c4d5e6f02"

    public static func demoEnvelopes() throws -> [RecordEnvelope] {
        let json = """
        [
          {
            "kind": "manifest",
            "key": "library",
            "version": 2,
            "seq": 20,
            "deleted": false,
            "sortKey": "2026-10-30T10:15:00.000Z",
            "body": {
              "schemaVersion": 1,
              "libraryName": "Sample library",
              "macName": "Sample Computer",
              "dataClasses": {
                "meetings": true,
                "transcripts": true,
                "digests": true,
                "timeline": true,
                "windowTitles": true,
                "people": true,
                "projects": true,
                "reviewDesk": true
              },
              "historyDays": 0,
              "askEnabled": true,
              "recordingsEnabled": true,
              "generatedAt": "2026-10-30T10:15:00.000Z"
            }
          },
          {
            "kind": "reviewDocument",
            "key": "\(demoDocumentID)",
            "version": 1,
            "seq": 21,
            "deleted": false,
            "sortKey": "2026-10-30T10:14:00.000Z",
            "body": {
              "id": "\(demoDocumentID)",
              "title": "Plan: Three-step onboarding rollout",
              "kind": "plan",
              "status": "open",
              "sourceKind": "agentPlan",
              "sourceId": "claude-code",
              "sourceLabel": "Claude Code",
              "sourceMeetingId": "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e01",
              "sourceProjectId": "7a1d0c55-2b8f-4f3a-a6c4-5e6f7a8b9c01",
              "projectName": "Onboarding",
              "currentRevisionHash": "\(demoRevisionHash)",
              "createdAt": "2026-10-30T09:00:00.000Z",
              "updatedAt": "2026-10-30T10:14:00.000Z",
              "revisions": [
                {
                  "revisionHash": "\(demoRevisionHash)",
                  "shortHash": "4f8a9c12",
                  "sourceMarkdown": "# Plan: Three-step onboarding rollout\\n\\n## Goal\\nShip the three-step onboarding flow behind a feature flag for five pilot customers.\\n\\n## Steps\\n1. Merge import and template selection into step two.\\n2. Gate rollout behind onboardingThreeStepEnabled.\\n3. Run five-customer usability study with Maya.\\n\\n## Risks & open questions\\n- Confirm rollback behavior for partially imported workspaces.",
                  "pagePreset": "a5",
                  "laidOutPageCount": 1,
                  "truncated": false,
                  "overOnePageWarning": false,
                  "createdAt": "2026-10-30T10:10:00.000Z",
                  "pages": [
                    {
                      "pageIndex": 0,
                      "widthPoints": 419.53,
                      "heightPoints": 595.28,
                      "marginPoints": 56.69,
                      "plainText": "Plan: Three-step onboarding rollout\\nGoal\\nShip the three-step onboarding flow behind a feature flag for five pilot customers.\\nSteps\\n1. Merge import and template selection into step two.\\n2. Gate rollout behind onboardingThreeStepEnabled.\\n3. Run five-customer usability study with Maya.\\nRisks & open questions\\n- Confirm rollback behavior for partially imported workspaces.",
                      "lines": [
                        { "blockId": "b0", "kind": "heading1", "text": "Plan: Three-step onboarding rollout", "indentLevel": 0, "startOffset": 0, "endOffset": 35, "rect": { "x": 0.135, "y": 0.095, "width": 0.73, "height": 0.042 }, "isBold": true, "isItalic": false, "isCode": false },
                        { "blockId": "b1", "kind": "heading2", "text": "Goal", "indentLevel": 0, "startOffset": 0, "endOffset": 4, "rect": { "x": 0.135, "y": 0.16, "width": 0.73, "height": 0.03 }, "isBold": true, "isItalic": false, "isCode": false },
                        { "blockId": "b2", "kind": "paragraph", "text": "Ship the three-step onboarding flow behind a feature flag for five pilot customers.", "indentLevel": 0, "startOffset": 0, "endOffset": 83, "rect": { "x": 0.135, "y": 0.20, "width": 0.73, "height": 0.055 }, "isBold": false, "isItalic": false, "isCode": false },
                        { "blockId": "b3", "kind": "heading2", "text": "Steps", "indentLevel": 0, "startOffset": 0, "endOffset": 5, "rect": { "x": 0.135, "y": 0.28, "width": 0.73, "height": 0.03 }, "isBold": true, "isItalic": false, "isCode": false },
                        { "blockId": "b4", "kind": "numberedItem", "text": "Merge import and template selection into step two.", "prefix": "1.", "indentLevel": 1, "startOffset": 0, "endOffset": 50, "rect": { "x": 0.16, "y": 0.32, "width": 0.70, "height": 0.042 }, "isBold": false, "isItalic": false, "isCode": false },
                        { "blockId": "b5", "kind": "numberedItem", "text": "Gate rollout behind onboardingThreeStepEnabled.", "prefix": "2.", "indentLevel": 1, "startOffset": 0, "endOffset": 47, "rect": { "x": 0.16, "y": 0.37, "width": 0.70, "height": 0.042 }, "isBold": false, "isItalic": false, "isCode": false },
                        { "blockId": "b6", "kind": "numberedItem", "text": "Run five-customer usability study with Maya.", "prefix": "3.", "indentLevel": 1, "startOffset": 0, "endOffset": 44, "rect": { "x": 0.16, "y": 0.42, "width": 0.70, "height": 0.042 }, "isBold": false, "isItalic": false, "isCode": false },
                        { "blockId": "b7", "kind": "heading2", "text": "Risks & open questions", "indentLevel": 0, "startOffset": 0, "endOffset": 22, "rect": { "x": 0.135, "y": 0.50, "width": 0.73, "height": 0.03 }, "isBold": true, "isItalic": false, "isCode": false },
                        { "blockId": "b8", "kind": "bulletItem", "text": "Confirm rollback behavior for partially imported workspaces.", "prefix": "•", "indentLevel": 1, "startOffset": 0, "endOffset": 60, "rect": { "x": 0.16, "y": 0.54, "width": 0.70, "height": 0.045 }, "isBold": false, "isItalic": false, "isCode": false }
                      ]
                    }
                  ]
                },
                {
                  "revisionHash": "\(demoPriorRevisionHash)",
                  "shortHash": "1a2b3c4d",
                  "sourceMarkdown": "# Plan: Five-step onboarding draft\\n\\nOriginal five-step layout before design review.",
                  "pagePreset": "a5",
                  "laidOutPageCount": 1,
                  "truncated": false,
                  "overOnePageWarning": false,
                  "createdAt": "2026-10-29T08:45:00.000Z",
                  "pages": [
                    {
                      "pageIndex": 0,
                      "widthPoints": 419.53,
                      "heightPoints": 595.28,
                      "marginPoints": 56.69,
                      "plainText": "Plan: Five-step onboarding draft\\nOriginal five-step layout before design review.",
                      "lines": [
                        { "blockId": "b0", "kind": "heading1", "text": "Plan: Five-step onboarding draft", "indentLevel": 0, "startOffset": 0, "endOffset": 32, "rect": { "x": 0.135, "y": 0.095, "width": 0.73, "height": 0.042 }, "isBold": true, "isItalic": false, "isCode": false },
                        { "blockId": "b1", "kind": "paragraph", "text": "Original five-step layout before design review.", "indentLevel": 0, "startOffset": 0, "endOffset": 47, "rect": { "x": 0.135, "y": 0.16, "width": 0.73, "height": 0.045 }, "isBold": false, "isItalic": false, "isCode": false }
                      ]
                    }
                  ]
                }
              ],
              "annotations": [
                {
                  "id": "ann-demo-1",
                  "revisionHash": "\(demoRevisionHash)",
                  "pageIndex": 0,
                  "kind": "note",
                  "rect": { "x": 0.16, "y": 0.54, "width": 0.68, "height": 0.045 },
                  "strokes": [],
                  "excerpt": "Confirm rollback behavior for partially imported workspaces.",
                  "typedText": "Add an automated migration test before flipping the flag.",
                  "transcriptionAccepted": false,
                  "createdAt": "2026-10-30T10:12:00.000Z",
                  "updatedAt": "2026-10-30T10:12:00.000Z",
                  "sourceDevice": "mac"
                }
              ]
            }
          },
          {
            "kind": "reviewFollowUp",
            "key": "\(demoFollowUpID)",
            "version": 1,
            "seq": 22,
            "deleted": false,
            "sortKey": "2026-10-30T10:15:00.000Z",
            "body": {
              "id": "\(demoFollowUpID)",
              "sourceKind": "codingAgentSession",
              "sourceId": "burst-onboarding-1",
              "sourceHash": "aaaa1111bbbb2222",
              "sourceLabel": "Claude Code · Onboarding",
              "sourceDocumentId": "\(demoDocumentID)",
              "sourceMeetingId": "3f6c2a10-8a4e-4d2b-9b1e-0a1b2c3d4e01",
              "sourceProjectId": "7a1d0c55-2b8f-4f3a-a6c4-5e6f7a8b9c01",
              "kind": "unmetPlanStep",
              "title": "Rollback test missing from export PR",
              "reason": "Plan step 2 requires verifying rollback behavior before pilot rollout.",
              "excerpt": "TODO: add rollback check for partially imported workspaces",
              "confidence": 0.89,
              "status": "open",
              "updatedAt": "2026-10-30T10:15:00.000Z"
            }
          }
        ]
        """
        return try CompanionJSON.decode([RecordEnvelope].self, from: json)
    }
}
