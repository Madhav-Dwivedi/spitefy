use egui::epaint::{PathShape, PathStroke};
use egui::{Color32, CornerRadius, Painter, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    BrandMark,
    Home,
    Library,
    Filter,
    Heart,
    HeartFilled,
    Search,
    Settings,
    Folder,
    FolderOpen,
    ChevronRight,
    ChevronDown,
    ChevronLeft,
    SidebarClose,
    SidebarOpen,
    Refresh,
    Play,
    Pause,
    SkipBack,
    SkipForward,
    Shuffle,
    Repeat,
    RepeatOne,
    VolumeHigh,
    VolumeLow,
    VolumeMute,
    Queue,
    Lyrics,
    Expand,
    WinMinimize,
    WinMaximize,
    WinRestore,
    WinClose,
    MusicNote,
    AudioLines,
    AlertCircle,
    Check,
    Copy,
    LogOut,
    Trash,
    Palette,
    Cpu,
    Devices,
    MiniPlayer,
    Sliders,
}

pub fn icon_widget(ui: &mut Ui, size: f32, icon: Icon, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), rect.center(), size, icon, color);
    }
    resp
}

pub fn paint_icon(painter: &Painter, center: Pos2, size: f32, icon: Icon, color: Color32) {
    let s = size / 24.0;
    let sw = (1.55 * (size / 16.0).clamp(0.85, 1.35)).max(1.2);
    let p = |x: f32, y: f32| -> Pos2 { pos2(center.x + (x - 12.0) * s, center.y + (y - 12.0) * s) };
    let stroke = Stroke::new(sw, color);
    let path_stroke = PathStroke::new(sw, color);

    let line_pts = |pts: &[(f32, f32)]| {
        let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| p(x, y)).collect();
        painter.add(PathShape::line(mapped, path_stroke.clone()));
    };
    let closed_pts = |pts: &[(f32, f32)], fill: Color32| {
        let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| p(x, y)).collect();
        painter.add(PathShape::closed_line(mapped, path_stroke.clone()));
        let _ = fill;
    };

    match icon {
        Icon::BrandMark => {
            // Flat three-bar soundwave mark (clean geometric logo)
            let w = (2.6 * s).max(1.8);
            for (x, y1, y2) in [(6.5, 9.0, 15.0), (12.0, 5.0, 19.0), (17.5, 8.0, 16.0)] {
                painter.line_segment([p(x, y1), p(x, y2)], Stroke::new(w, color));
            }
        }
        Icon::Home => {
            line_pts(&[(3.5, 11.0), (12.0, 4.2), (20.5, 11.0)]);
            line_pts(&[(6.0, 9.6), (6.0, 19.5), (18.0, 19.5), (18.0, 9.6)]);
            line_pts(&[(10.0, 19.5), (10.0, 14.2), (14.0, 14.2), (14.0, 19.5)]);
        }
        Icon::Library => {
            painter.line_segment([p(5.2, 5.2), p(5.2, 18.8)], stroke);
            painter.line_segment([p(9.6, 5.2), p(9.6, 18.8)], stroke);
            painter.line_segment([p(13.8, 5.5), p(18.6, 18.5)], stroke);
            painter.line_segment([p(4.0, 18.8), p(20.0, 18.8)], stroke);
        }
        Icon::Filter => {
            closed_pts(
                &[
                    (4.0, 6.2),
                    (20.0, 6.2),
                    (14.0, 12.8),
                    (14.0, 18.8),
                    (10.0, 16.8),
                    (10.0, 12.8),
                ],
                Color32::TRANSPARENT,
            );
        }
        Icon::Heart | Icon::HeartFilled => {
            let pts = [
                (12.0, 20.2),
                (4.6, 13.4),
                (3.4, 9.6),
                (4.8, 6.2),
                (8.2, 5.0),
                (12.0, 7.6),
                (15.8, 5.0),
                (19.2, 6.2),
                (20.6, 9.6),
                (19.4, 13.4),
            ];
            let mapped: Vec<Pos2> = pts.iter().map(|&(x, y)| p(x, y)).collect();
            if icon == Icon::HeartFilled {
                painter.add(PathShape::convex_polygon(
                    mapped,
                    color,
                    Stroke::new(sw * 0.8, color),
                ));
            } else {
                painter.add(PathShape::closed_line(mapped, path_stroke.clone()));
            }
        }
        Icon::Search => {
            painter.circle_stroke(p(10.5, 10.5), 6.2 * s, stroke);
            painter.line_segment([p(15.2, 15.2), p(20.0, 20.0)], stroke);
        }
        Icon::Settings => {
            painter.circle_stroke(p(12.0, 12.0), 3.0 * s, stroke);
            painter.circle_stroke(p(12.0, 12.0), 7.2 * s, stroke);
            for i in 0..4 {
                let a = (i as f32) * std::f32::consts::FRAC_PI_4;
                let dx = a.cos();
                let dy = a.sin();
                painter.line_segment(
                    [p(12.0 + dx * 7.2, 12.0 + dy * 7.2), p(12.0 + dx * 9.8, 12.0 + dy * 9.8)],
                    stroke,
                );
                painter.line_segment(
                    [p(12.0 - dx * 7.2, 12.0 - dy * 7.2), p(12.0 - dx * 9.8, 12.0 - dy * 9.8)],
                    stroke,
                );
            }
        }
        Icon::Folder => {
            closed_pts(
                &[(3.5, 6.5), (9.5, 6.5), (11.5, 8.8), (20.5, 8.8), (20.5, 18.5), (3.5, 18.5)],
                Color32::TRANSPARENT,
            );
        }
        Icon::FolderOpen => {
            line_pts(&[(3.5, 18.0), (3.5, 6.5), (9.5, 6.5), (11.5, 8.8), (19.5, 8.8), (19.5, 11.2)]);
            closed_pts(
                &[(3.5, 18.0), (5.8, 11.5), (21.2, 11.5), (18.8, 18.0)],
                Color32::TRANSPARENT,
            );
        }
        Icon::ChevronRight => {
            line_pts(&[(9.5, 6.5), (15.0, 12.0), (9.5, 17.5)]);
        }
        Icon::ChevronDown => {
            line_pts(&[(6.5, 9.5), (12.0, 15.0), (17.5, 9.5)]);
        }
        Icon::ChevronLeft => {
            line_pts(&[(14.5, 6.5), (9.0, 12.0), (14.5, 17.5)]);
        }
        Icon::SidebarClose => {
            painter.rect_stroke(
                Rect::from_min_max(p(3.5, 4.5), p(20.5, 19.5)),
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([p(9.5, 4.5), p(9.5, 19.5)], stroke);
            line_pts(&[(15.8, 9.5), (13.2, 12.0), (15.8, 14.5)]);
        }
        Icon::SidebarOpen => {
            painter.rect_stroke(
                Rect::from_min_max(p(3.5, 4.5), p(20.5, 19.5)),
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.line_segment([p(9.5, 4.5), p(9.5, 19.5)], stroke);
            line_pts(&[(13.6, 9.5), (16.2, 12.0), (13.6, 14.5)]);
        }
        Icon::Refresh => {
            line_pts(&[
                (19.0, 10.5),
                (17.2, 6.5),
                (12.2, 5.2),
                (7.4, 7.2),
                (5.6, 12.0),
                (7.4, 16.8),
                (12.2, 18.8),
                (17.0, 17.0),
            ]);
            line_pts(&[(15.2, 10.5), (19.0, 10.5), (19.2, 6.8)]);
        }
        Icon::Play => {
            let tri = vec![p(7.2, 5.0), p(19.2, 12.0), p(7.2, 19.0)];
            painter.add(PathShape::convex_polygon(tri, color, Stroke::NONE));
        }
        Icon::Pause => {
            let bw = (3.4 * s).max(2.2);
            painter.rect_filled(
                Rect::from_min_max(pos2(p(7.5, 5.5).x - bw * 0.4, p(7.5, 5.5).y), pos2(p(7.5, 5.5).x + bw * 0.6, p(7.5, 18.5).y)),
                CornerRadius::same(1),
                color,
            );
            painter.rect_filled(
                Rect::from_min_max(pos2(p(16.5, 5.5).x - bw * 0.6, p(16.5, 5.5).y), pos2(p(16.5, 5.5).x + bw * 0.4, p(16.5, 18.5).y)),
                CornerRadius::same(1),
                color,
            );
        }
        Icon::SkipBack => {
            painter.line_segment([p(6.2, 5.8), p(6.2, 18.2)], Stroke::new((sw * 1.2).max(1.5), color));
            let tri = vec![p(18.0, 5.8), p(9.0, 12.0), p(18.0, 18.2)];
            painter.add(PathShape::convex_polygon(tri, color, Stroke::NONE));
        }
        Icon::SkipForward => {
            let tri = vec![p(6.0, 5.8), p(15.0, 12.0), p(6.0, 18.2)];
            painter.add(PathShape::convex_polygon(tri, color, Stroke::NONE));
            painter.line_segment([p(17.8, 5.8), p(17.8, 18.2)], Stroke::new((sw * 1.2).max(1.5), color));
        }
        Icon::Shuffle => {
            line_pts(&[(4.0, 17.2), (9.5, 17.2), (14.5, 6.8), (19.5, 6.8)]);
            line_pts(&[(4.0, 6.8), (9.5, 6.8), (14.5, 17.2), (19.5, 17.2)]);
            line_pts(&[(16.8, 4.4), (19.6, 6.8), (16.8, 9.2)]);
            line_pts(&[(16.8, 14.8), (19.6, 17.2), (16.8, 19.6)]);
        }
        Icon::Repeat | Icon::RepeatOne => {
            line_pts(&[(4.5, 11.2), (4.5, 7.6), (18.8, 7.6)]);
            line_pts(&[(16.2, 5.0), (19.0, 7.6), (16.2, 10.2)]);
            line_pts(&[(19.5, 12.8), (19.5, 16.4), (5.2, 16.4)]);
            line_pts(&[(7.8, 13.8), (5.0, 16.4), (7.8, 19.0)]);
            if icon == Icon::RepeatOne {
                painter.circle_filled(p(19.2, 5.2), 2.4 * s, color);
            }
        }
        Icon::VolumeHigh => {
            let body = vec![p(4.2, 9.4), p(7.8, 9.4), p(12.2, 5.6), p(12.2, 18.4), p(7.8, 14.6), p(4.2, 14.6)];
            painter.add(PathShape::closed_line(body, path_stroke.clone()));
            line_pts(&[(15.5, 9.2), (16.6, 12.0), (15.5, 14.8)]);
            line_pts(&[(18.2, 7.0), (19.8, 12.0), (18.2, 17.0)]);
        }
        Icon::VolumeLow => {
            let body = vec![p(4.2, 9.4), p(7.8, 9.4), p(12.2, 5.6), p(12.2, 18.4), p(7.8, 14.6), p(4.2, 14.6)];
            painter.add(PathShape::closed_line(body, path_stroke.clone()));
            line_pts(&[(15.8, 9.4), (16.8, 12.0), (15.8, 14.6)]);
        }
        Icon::VolumeMute => {
            let body = vec![p(4.2, 9.4), p(7.8, 9.4), p(12.2, 5.6), p(12.2, 18.4), p(7.8, 14.6), p(4.2, 14.6)];
            painter.add(PathShape::closed_line(body, path_stroke.clone()));
            painter.line_segment([p(15.5, 9.5), p(20.0, 14.5)], stroke);
            painter.line_segment([p(20.0, 9.5), p(15.5, 14.5)], stroke);
        }
        Icon::Queue => {
            painter.line_segment([p(4.5, 7.0), p(19.5, 7.0)], stroke);
            painter.line_segment([p(4.5, 12.0), p(19.5, 12.0)], stroke);
            painter.line_segment([p(4.5, 17.0), p(14.5, 17.0)], stroke);
        }
        Icon::Lyrics => {
            closed_pts(
                &[(4.5, 5.2), (19.5, 5.2), (19.5, 16.5), (10.5, 16.5), (6.5, 19.6), (6.5, 16.5), (4.5, 16.5)],
                Color32::TRANSPARENT,
            );
            painter.line_segment([p(8.0, 9.5), p(16.0, 9.5)], stroke);
            painter.line_segment([p(8.0, 12.8), p(13.5, 12.8)], stroke);
        }
        Icon::Expand => {
            line_pts(&[(14.5, 5.0), (19.0, 5.0), (19.0, 9.5)]);
            painter.line_segment([p(13.5, 10.5), p(19.0, 5.0)], stroke);
            line_pts(&[(9.5, 19.0), (5.0, 19.0), (5.0, 14.5)]);
            painter.line_segment([p(10.5, 13.5), p(5.0, 19.0)], stroke);
        }
        Icon::WinMinimize => {
            painter.line_segment([p(6.0, 12.0), p(18.0, 12.0)], Stroke::new(1.15, color));
        }
        Icon::WinMaximize => {
            painter.rect_stroke(
                Rect::from_min_max(p(6.5, 6.5), p(17.5, 17.5)),
                CornerRadius::same(1),
                Stroke::new(1.15, color),
                egui::StrokeKind::Inside,
            );
        }
        Icon::WinRestore => {
            painter.rect_stroke(
                Rect::from_min_max(p(6.2, 8.8), p(15.2, 17.8)),
                CornerRadius::same(1),
                Stroke::new(1.1, color),
                egui::StrokeKind::Inside,
            );
            let s_win = PathStroke::new(1.1, color);
            let mapped = vec![p(8.8, 8.8), p(8.8, 6.2), p(17.8, 6.2), p(17.8, 15.2), p(15.2, 15.2)];
            painter.add(PathShape::line(mapped, s_win));
        }
        Icon::WinClose => {
            let s_close = Stroke::new(1.25, color);
            painter.line_segment([p(6.5, 6.5), p(17.5, 17.5)], s_close);
            painter.line_segment([p(17.5, 6.5), p(6.5, 17.5)], s_close);
        }
        Icon::MusicNote => {
            line_pts(&[(9.5, 16.5), (9.5, 6.2), (18.5, 4.8), (18.5, 14.5)]);
            painter.circle_stroke(p(7.2, 17.0), 2.3 * s, stroke);
            painter.circle_stroke(p(16.2, 15.2), 2.3 * s, stroke);
        }
        Icon::AudioLines => {
            for (x, y1, y2) in [(4.5, 10.0, 14.0), (8.2, 7.0, 17.0), (12.0, 4.5, 19.5), (15.8, 8.0, 16.0), (19.5, 10.5, 13.5)] {
                painter.line_segment([p(x, y1), p(x, y2)], stroke);
            }
        }
        Icon::AlertCircle => {
            painter.circle_stroke(p(12.0, 12.0), 8.2 * s, stroke);
            painter.line_segment([p(12.0, 8.0), p(12.0, 13.0)], stroke);
            painter.circle_filled(p(12.0, 16.2), 0.9 * s, color);
        }
        Icon::Check => {
            line_pts(&[(5.5, 12.5), (10.0, 17.0), (18.8, 7.2)]);
        }
        Icon::Copy => {
            painter.rect_stroke(
                Rect::from_min_max(p(8.8, 8.8), p(18.5, 18.5)),
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            line_pts(&[(15.2, 8.8), (15.2, 5.5), (5.5, 5.5), (5.5, 15.2), (8.8, 15.2)]);
        }
        Icon::LogOut => {
            line_pts(&[(9.5, 5.2), (5.2, 5.2), (5.2, 18.8), (9.5, 18.8)]);
            painter.line_segment([p(9.5, 12.0), p(19.2, 12.0)], stroke);
            line_pts(&[(15.6, 8.4), (19.2, 12.0), (15.6, 15.6)]);
        }
        Icon::Trash => {
            painter.line_segment([p(4.8, 7.0), p(19.2, 7.0)], stroke);
            line_pts(&[(9.2, 7.0), (9.8, 4.8), (14.2, 4.8), (14.8, 7.0)]);
            closed_pts(&[(6.5, 7.0), (17.5, 7.0), (16.5, 19.2), (7.5, 19.2)], Color32::TRANSPARENT);
            painter.line_segment([p(10.2, 10.5), p(10.2, 15.8)], stroke);
            painter.line_segment([p(13.8, 10.5), p(13.8, 15.8)], stroke);
        }
        Icon::Palette => {
            painter.circle_stroke(p(12.0, 12.0), 8.2 * s, stroke);
            painter.circle_filled(p(9.0, 9.5), 1.1 * s, color);
            painter.circle_filled(p(14.0, 8.5), 1.1 * s, color);
            painter.circle_filled(p(15.8, 12.5), 1.1 * s, color);
            painter.circle_filled(p(9.5, 14.5), 1.1 * s, color);
        }
        Icon::Cpu => {
            painter.rect_stroke(
                Rect::from_min_max(p(6.8, 6.8), p(17.2, 17.2)),
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.rect_stroke(
                Rect::from_min_max(p(9.8, 9.8), p(14.2, 14.2)),
                CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Inside,
            );
            for offset in [9.5, 14.5] {
                painter.line_segment([p(offset, 4.2), p(offset, 6.8)], stroke);
                painter.line_segment([p(offset, 17.2), p(offset, 19.8)], stroke);
                painter.line_segment([p(4.2, offset), p(6.8, offset)], stroke);
                painter.line_segment([p(17.2, offset), p(19.8, offset)], stroke);
            }
        }
        Icon::Devices => {
            // Monitor + small companion phone silhouette
            line_pts(&[(13.5, 16.5), (3.5, 16.5), (3.5, 6.0), (16.5, 6.0), (16.5, 9.2)]);
            painter.line_segment([p(7.5, 19.2), p(12.2, 19.2)], stroke);
            painter.line_segment([p(9.8, 16.5), p(9.8, 19.2)], stroke);
            painter.rect_stroke(
                Rect::from_min_max(p(14.8, 10.2), p(20.6, 19.2)),
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.circle_filled(p(17.7, 17.2), 0.7 * s, color);
        }
        Icon::MiniPlayer => {
            painter.rect_stroke(
                Rect::from_min_max(p(3.5, 5.2), p(20.5, 18.8)),
                CornerRadius::same(2),
                stroke,
                egui::StrokeKind::Inside,
            );
            painter.rect_filled(
                Rect::from_min_max(p(11.8, 11.4), p(18.6, 16.8)),
                CornerRadius::same(1),
                color,
            );
        }
        Icon::Sliders => {
            for (y, kx) in [(7.0, 9.0), (12.0, 15.5), (17.0, 10.5)] {
                painter.line_segment([p(4.0, y), p(20.0, y)], stroke);
                painter.circle_filled(p(kx, y), 2.1 * s, color);
            }
        }
    }
}
