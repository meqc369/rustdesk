// Qianchen Desk: colours and the building blocks of the device list and detail panel.
// Only depends on Flutter, so it can be rendered in a plain widget test without the Rust side.
import 'package:flutter/material.dart';

/// Latin text and digits use the bundled Manrope; Chinese falls back to the system UI font.
const String kQcFont = 'Manrope';
const List<String> kQcFontFallback = [
  'PingFang SC',
  'Microsoft YaHei UI',
  'Microsoft YaHei',
  'Noto Sans CJK SC',
  'Source Han Sans SC',
];

class QcPalette {
  final Color brand; // 千尘绿, same as the app icon
  final Color brandDeep;
  final Color page; // behind cards
  final Color card;
  final Color line;
  final Color ink;
  final Color muted;
  final Color online;
  final Color offline;
  final Color amber;

  const QcPalette._(this.brand, this.brandDeep, this.page, this.card, this.line,
      this.ink, this.muted, this.online, this.offline, this.amber);

  static const light = QcPalette._(
      Color(0xFF12806F),
      Color(0xFF0B5F52),
      Color(0xFFF2F5F4),
      Colors.white,
      Color(0xFFE1E8E5),
      Color(0xFF1D2522),
      Color(0xFF6A7672),
      Color(0xFF1FA463),
      Color(0xFFAAB3B0),
      Color(0xFFC0761A));
  static const dark = QcPalette._(
      Color(0xFF27A68F),
      Color(0xFF7FD3C2),
      Color(0xFF18191E),
      Color(0xFF22242A),
      Color(0xFF30333B),
      Color(0xFFE6E9E8),
      Color(0xFF9AA4A1),
      Color(0xFF34C17E),
      Color(0xFF5E6563),
      Color(0xFFE0A04A));

  static QcPalette of(BuildContext context) =>
      Theme.of(context).brightness == Brightness.dark ? dark : light;
}

/// White card with a hairline border: the panel's only surface style (no shadows, no fills).
BoxDecoration qcCard(BuildContext context, {double radius = 14}) {
  final c = QcPalette.of(context);
  return BoxDecoration(
    color: c.card,
    borderRadius: BorderRadius.circular(radius),
    border: Border.all(color: c.line),
  );
}

/// Platform icon on a tile: solid green when the device is online, outlined grey when not,
/// so online devices stand out when scanning the list.
class QcAvatar extends StatelessWidget {
  final IconData icon;
  final double size;
  final bool online;
  const QcAvatar(
      {super.key, required this.icon, required this.size, required this.online});

  @override
  Widget build(BuildContext context) {
    final c = QcPalette.of(context);
    final dot = (size * 0.26).clamp(8.0, 14.0);
    return SizedBox(
      width: size + 2,
      height: size + 2,
      child: Stack(children: [
        Container(
          width: size,
          height: size,
          decoration: BoxDecoration(
            borderRadius: BorderRadius.circular(size * 0.3),
            gradient: online
                ? LinearGradient(
                    begin: Alignment.topLeft,
                    end: Alignment.bottomRight,
                    colors: [
                      Color.lerp(c.brand, Colors.white, 0.12)!,
                      Color.lerp(c.brand, Colors.black, 0.28)!
                    ])
                : null,
            color: online ? null : c.page,
            border: online ? null : Border.all(color: c.line),
          ),
          child: Center(
            child: Icon(icon,
                size: size * 0.5, color: online ? Colors.white : c.offline),
          ),
        ),
        if (online)
          Positioned(
            right: 0,
            bottom: 0,
            child: Container(
              width: dot,
              height: dot,
              decoration: BoxDecoration(
                shape: BoxShape.circle,
                color: c.online,
                border: Border.all(color: c.card, width: 2),
              ),
            ),
          ),
      ]),
    );
  }
}

class QcChip extends StatelessWidget {
  final String text;
  final Color color;
  final IconData? icon;
  const QcChip(this.text, this.color, {super.key, this.icon});

  @override
  Widget build(BuildContext context) => Container(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 3),
        decoration: BoxDecoration(
            color: color.withOpacity(0.10), borderRadius: BorderRadius.circular(6)),
        child: Row(mainAxisSize: MainAxisSize.min, children: [
          if (icon != null)
            Padding(
                padding: const EdgeInsets.only(right: 4),
                child: Icon(icon, size: 12, color: color)),
          Text(text,
              style: TextStyle(
                  fontSize: 12, height: 1.3, color: color, fontWeight: FontWeight.w600)),
        ]),
      );
}

/// One device in the list.
class QcDeviceTile extends StatelessWidget {
  final Widget avatar;
  final String name;
  final String idText;
  final String sub; // IP or "last seen"
  final bool subAccent; // same LAN: shown in green with a LAN icon
  final Widget? badge;
  final bool selected;
  final bool online;
  final VoidCallback? onTap;
  final VoidCallback? onDoubleTap;
  final GestureTapDownCallback? onSecondaryTapDown;
  final String? subTooltip;

  const QcDeviceTile({
    super.key,
    required this.avatar,
    required this.name,
    required this.idText,
    required this.sub,
    this.subAccent = false,
    this.badge,
    required this.selected,
    required this.online,
    this.onTap,
    this.onDoubleTap,
    this.onSecondaryTapDown,
    this.subTooltip,
  });

  @override
  Widget build(BuildContext context) {
    final c = QcPalette.of(context);
    final meta = TextStyle(
        fontSize: 12,
        height: 1.3,
        color: c.muted,
        fontFeatures: const [FontFeature.tabularFigures()]);
    Widget subText = Text(sub,
        maxLines: 1,
        overflow: TextOverflow.ellipsis,
        style: meta.copyWith(
            color: subAccent ? c.brand : c.muted,
            fontWeight: subAccent ? FontWeight.w600 : FontWeight.w400));
    return Padding(
      padding: const EdgeInsets.symmetric(horizontal: 10, vertical: 2),
      child: Material(
        color: selected ? c.brand.withOpacity(0.09) : Colors.transparent,
        borderRadius: BorderRadius.circular(12),
        child: InkWell(
          borderRadius: BorderRadius.circular(12),
          hoverColor: c.brand.withOpacity(0.05),
          onTap: onTap,
          onDoubleTap: onDoubleTap,
          onSecondaryTapDown: onSecondaryTapDown,
          child: Stack(children: [
            if (selected)
              Positioned(
                left: 0,
                top: 12,
                bottom: 12,
                child: Container(
                  width: 3,
                  decoration: BoxDecoration(
                      color: c.brand, borderRadius: BorderRadius.circular(2)),
                ),
              ),
            Padding(
              padding: const EdgeInsets.fromLTRB(12, 9, 10, 9),
              child: Row(children: [
                avatar,
                const SizedBox(width: 12),
                Expanded(
                  child: Column(
                    crossAxisAlignment: CrossAxisAlignment.start,
                    children: [
                      Row(children: [
                        Flexible(
                          child: Text(name,
                              maxLines: 1,
                              overflow: TextOverflow.ellipsis,
                              style: TextStyle(
                                  fontSize: 14,
                                  height: 1.3,
                                  color: online ? c.ink : c.ink.withOpacity(0.62),
                                  fontWeight: FontWeight.w600)),
                        ),
                        if (badge != null)
                          Padding(padding: const EdgeInsets.only(left: 6), child: badge),
                      ]),
                      const SizedBox(height: 3),
                      Row(children: [
                        Text(idText, style: meta),
                        if (sub.isNotEmpty) ...[
                          Text('   ', style: meta),
                          if (subAccent)
                            Padding(
                              padding: const EdgeInsets.only(right: 3),
                              child: Icon(Icons.lan_rounded, size: 12, color: c.brand),
                            ),
                          Flexible(
                              child: subTooltip == null
                                  ? subText
                                  : Tooltip(message: subTooltip!, child: subText)),
                        ],
                      ]),
                    ],
                  ),
                ),
              ]),
            ),
          ]),
        ),
      ),
    );
  }
}

/// Header of the detail panel: avatar, name, device code, chips and the main action.
class QcDetailHeader extends StatelessWidget {
  final Widget avatar;
  final String name;
  final String idText;
  final Widget? idTrailing;
  final Widget? editButton;
  final List<Widget> chips;
  final Widget action;
  final bool online;

  const QcDetailHeader({
    super.key,
    required this.avatar,
    required this.name,
    required this.idText,
    this.idTrailing,
    this.editButton,
    required this.chips,
    required this.action,
    required this.online,
  });

  @override
  Widget build(BuildContext context) {
    final c = QcPalette.of(context);
    return Container(
      padding: const EdgeInsets.fromLTRB(20, 18, 18, 18),
      decoration: qcCard(context, radius: 16),
      child: LayoutBuilder(builder: (context, box) {
        // Narrow window: the button goes under the name so the name keeps one line.
        final narrow = box.maxWidth < 460;
        final info = Column(
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            Row(children: [
              Flexible(
                child: Tooltip(
                  message: name,
                  waitDuration: const Duration(milliseconds: 600),
                  child: Text(name,
                      maxLines: 1,
                      overflow: TextOverflow.ellipsis,
                      style: TextStyle(
                          fontSize: 21,
                          height: 1.25,
                          color: c.ink,
                          fontWeight: FontWeight.w800)),
                ),
              ),
              if (editButton != null) editButton!,
            ]),
            const SizedBox(height: 2),
            Row(children: [
              SelectableText(idText,
                  style: TextStyle(
                      fontSize: 15,
                      height: 1.3,
                      letterSpacing: 0.6,
                      color: c.muted,
                      fontWeight: FontWeight.w600,
                      fontFeatures: const [FontFeature.tabularFigures()])),
              if (idTrailing != null) idTrailing!,
            ]),
            const SizedBox(height: 8),
            Wrap(spacing: 6, runSpacing: 6, children: chips),
          ],
        );
        final top = Row(children: [
          avatar,
          const SizedBox(width: 16),
          Expanded(child: info),
          if (!narrow) ...[const SizedBox(width: 12), action],
        ]);
        if (!narrow) return top;
        return Column(crossAxisAlignment: CrossAxisAlignment.stretch, children: [
          top,
          const SizedBox(height: 14),
          action,
        ]);
      }),
    );
  }
}

/// One fact in the detail card: icon, label, value (+ hint) and an optional trailing action.
class QcInfoRow extends StatelessWidget {
  final IconData icon;
  final String label;
  final String value;
  final String? hint;
  final bool accent;
  final Widget? trailing;

  const QcInfoRow({
    super.key,
    required this.icon,
    required this.label,
    required this.value,
    this.hint,
    this.accent = false,
    this.trailing,
  });

  @override
  Widget build(BuildContext context) {
    final c = QcPalette.of(context);
    return Padding(
      padding: const EdgeInsets.symmetric(vertical: 9),
      child: Row(children: [
        Container(
          width: 28,
          height: 28,
          decoration: BoxDecoration(
            color: (accent ? c.brand : c.muted).withOpacity(0.09),
            borderRadius: BorderRadius.circular(8),
          ),
          child: Icon(icon, size: 15, color: accent ? c.brand : c.muted),
        ),
        const SizedBox(width: 12),
        SizedBox(
          width: 72,
          child: Text(label, style: TextStyle(fontSize: 13, color: c.muted)),
        ),
        Expanded(
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              SelectableText(value,
                  style: TextStyle(
                      fontSize: 14,
                      height: 1.35,
                      color: accent ? c.brand : c.ink,
                      fontWeight: accent ? FontWeight.w700 : FontWeight.w500,
                      fontFeatures: const [FontFeature.tabularFigures()])),
              if (hint != null)
                Padding(
                  padding: const EdgeInsets.only(top: 2),
                  child: Text(hint!,
                      style: TextStyle(fontSize: 12, height: 1.35, color: c.muted)),
                ),
            ],
          ),
        ),
        if (trailing != null) trailing! else const SizedBox(height: 32),
      ]),
    );
  }
}

/// Title above a block in the detail panel.
class QcSectionTitle extends StatelessWidget {
  final String text;
  const QcSectionTitle(this.text, {super.key});

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.only(left: 2),
        child: Text(text,
            style: TextStyle(
                fontSize: 14,
                fontWeight: FontWeight.w700,
                color: QcPalette.of(context).ink)),
      );
}
