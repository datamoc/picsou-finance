# ADR: Rainbow chart colours as an opt-in

> Date: 2026-12-20
> Status: ✅ Active

## Context

DESIGN.md draws every breakdown in a ramp of one green. The owner of this fork asked for rainbow
colours to tell categories apart.

## Decision

A device setting, green by default, sets `data-palette` on `<html>`. In rainbow mode `index.css`
redefines `--slice-1..10` and colours the bars marked `data-rank`. One set of colours serves both
themes, with dark ink on every slice.

## Alternatives considered

- **Replace the green ramp for everyone**: rejected. The green identity stays the default.
- **Recolour the chart series and accent too**: rejected. Curves, buttons and status colours carry
  one meaning each.

## Reasoning

CSS does the switch, so charts need no knowledge of the setting.

## Trade-offs accepted

The lighter hues (yellow above all) have less than 3:1 against a white card. Each slice and bar
has its name beside it.
