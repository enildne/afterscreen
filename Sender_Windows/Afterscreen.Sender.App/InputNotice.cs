using System;
using System.Drawing;
using System.Windows.Forms;

namespace Afterscreen.Sender.App;

/// <summary>
/// A short notice over this PC's screen as input moves between the two machines (Mac <c>InputNotice</c>): ignores the mouse and
/// takes no focus. It goes on the streamed display, which the receiver shows, when this PC has one, else on the screen the
/// pointer is on.
/// </summary>
public static class InputNotice
{
    private static NoticeForm? _current;

    /// <param name="streamed">The streamed display's rectangle in desktop pixels, when there is one of its own.</param>
    public static void Show(string text, RectangleF? streamed)
    {
        try
        {
            _current?.Close();
            Screen screen;
            if (streamed is { } s)
                screen = Screen.FromRectangle(Rectangle.Round(s));
            else
                screen = Screen.FromPoint(Control.MousePosition);
            var form = new NoticeForm(text, screen.WorkingArea);
            _current = form;
            form.Show();
        }
        catch
        {
            // A notice is a nicety: never let it break the session
        }
    }

    public static void Close()
    {
        try { _current?.Close(); } catch { /* ignore */ }
        _current = null;
    }

    private sealed class NoticeForm : Form
    {
        private readonly string _text;
        private readonly System.Windows.Forms.Timer _hide = new() { Interval = 1400 };
        private readonly System.Windows.Forms.Timer _fade = new() { Interval = 30 };

        public NoticeForm(string text, Rectangle area)
        {
            _text = text;
            FormBorderStyle = FormBorderStyle.None;
            ShowInTaskbar = false;
            StartPosition = FormStartPosition.Manual;
            TopMost = true;
            BackColor = Color.FromArgb(20, 20, 22);
            Opacity = 0.9;
            using var font = new Font("Segoe UI", 15f, FontStyle.Regular);
            var size = TextRenderer.MeasureText(text, font);
            ClientSize = new Size(size.Width + 44, size.Height + 24);
            Location = new Point(area.Left + (area.Width - Width) / 2, area.Bottom - Height - 60);
            Font = font;
            Region = Rounded(ClientSize, 12);
            _hide.Tick += (_, _) => { _hide.Stop(); _fade.Start(); };
            _fade.Tick += (_, _) =>
            {
                Opacity -= 0.12;
                if (Opacity <= 0.05) Close();
            };
        }

        protected override bool ShowWithoutActivation => true;

        protected override CreateParams CreateParams
        {
            get
            {
                const int WS_EX_TOOLWINDOW = 0x80, WS_EX_NOACTIVATE = 0x08000000, WS_EX_TRANSPARENT = 0x20;
                var cp = base.CreateParams;
                cp.ExStyle |= WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT;
                return cp;
            }
        }

        protected override void OnShown(EventArgs e)
        {
            base.OnShown(e);
            _hide.Start();
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            base.OnPaint(e);
            TextRenderer.DrawText(e.Graphics, _text, Font, ClientRectangle, Color.White,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.NoPadding);
        }

        protected override void OnFormClosed(FormClosedEventArgs e)
        {
            _hide.Dispose();
            _fade.Dispose();
            if (ReferenceEquals(_current, this)) _current = null;
            base.OnFormClosed(e);
        }

        private static Region Rounded(Size size, int radius)
        {
            var path = new System.Drawing.Drawing2D.GraphicsPath();
            var d = radius * 2;
            path.AddArc(0, 0, d, d, 180, 90);
            path.AddArc(size.Width - d, 0, d, d, 270, 90);
            path.AddArc(size.Width - d, size.Height - d, d, d, 0, 90);
            path.AddArc(0, size.Height - d, d, d, 90, 90);
            path.CloseFigure();
            return new Region(path);
        }
    }
}
