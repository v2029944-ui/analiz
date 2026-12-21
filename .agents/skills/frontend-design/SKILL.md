---
name: frontend-design
description: Компоненты и компоновка «Анализа работ» 2.0. Используй для правок визуальной иерархии, отступов, тем и поведения элементов на разной ширине.
---

# Analytical frontend design
Inspired by [Anthropic frontend-design](https://github.com/anthropics/skills/tree/main/skills/frontend-design); original project-specific guidance.

- Inspect current screens, theme tokens, shared components and actual build entry points before editing. Preserve the established visual identity unless redesign is requested.
- Prioritize information density, legibility and clear hierarchy over decorative cards, gradients, oversized headings or motion. Use consistent spacing, typography, control heights and alignment.
- Reuse existing CSS variables and components; verify light/dark themes and all supported palettes, including hover, selected, disabled and focus states.
- Keep filters, navigation and primary actions predictable. Use available width efficiently; long Russian labels must wrap or truncate with accessible full text without hiding essential information.
- Respect existing scale options and narrow windows; avoid fixed dimensions that clip controls. Do not introduce frameworks, fonts, CDN or dependencies without approval.
- For Figma handoff use the supplied design only when requested; preserve functional behavior. Validate actual screenshots via ui-ux-review when available.
- В `tauri/unified-build.cjs` проверь, какие CSS входят в сборку. Проверь всплывающие меню отдельно от родительской панели, в том числе область вне области действия темы. Согласуй фон строки и цвет текста, иконки, отметки и границы во всех состояниях.
- Отделяй переход к разделу от команды, которая меняет данные. Покажи обязательный выбор источника до действия, причину запрета рядом с кнопкой и ход операции в видимой области. Проверь обратную связь после прокрутки и отмены.
