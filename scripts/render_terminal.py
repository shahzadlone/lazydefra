"""Render actual pyte cells collected by check-terminal.py --record (Pillow 13)."""
from PIL import Image, ImageDraw, ImageFont

# xterm palette entries used by the default LazyDefra theme.
COLORS = {
    'default': '#d8e6f5', '000000': '#071a2b', '0000ee': '#8ea7ff',
    '00ffff': '#67e1fa', '00ff00': '#8fcba6', 'ffff00': '#ffce80',
    'ff0000': '#ff9891', '7f7f7f': '#859ab3', 'e5e5e5': '#d4dcf4',
    'black': '#071a2b', 'brightcyan': '#67e1fa', 'brightgreen': '#8fcba6',
    'brightblack': '#859ab3', 'yellow': '#ffce80', 'cdcd00': '#ffce80',
}
BG = '#0d1726'
FONT = ImageFont.truetype('DejaVuSansMono.ttf', 16)
BOLD = ImageFont.truetype('DejaVuSansMono-Bold.ttf', 16)


def color(value):
    return COLORS.get(value, '#' + value if len(value) == 6 else value)


def render(screen, caption):
    width, height = screen.columns * 10 + 40, screen.lines * 20 + 92
    image = Image.new('RGB', (width, height), BG)
    draw = ImageDraw.Draw(image)
    draw.text((20, 14), 'LAZYDEFRA  /  REPLAY', fill='#67e1fa', font=BOLD)
    draw.text((width - 20, 14), f'{screen.columns} × {screen.lines}', anchor='ra', font=FONT, fill='#859ab3')
    for row in range(screen.lines):
        for col in range(screen.columns):
            cell = screen.buffer[row][col]
            x, y = 20 + col * 10, 44 + row * 20
            fg = color(cell.fg)
            bg = BG if cell.bg == 'default' else color(cell.bg)
            if cell.reverse:
                fg, bg = bg, fg
            if bg != BG:
                draw.rectangle((x, y, x + 9, y + 19), fill=bg)
            if cell.data.strip():
                draw.text((x, y + 15), cell.data, anchor='ls', font=BOLD if cell.bold else FONT, fill=fg)
    draw.text((20, height - 33), caption, font=BOLD, fill='#ffce80')
    return image


def save(frames, assets):
    frames[0].save(assets / 'replay-small.png', optimize=True)
    frames[2].save(assets / 'replay.png', optimize=True)
    first, *rest = frames[1:]
    first.save(assets / 'replay.gif', save_all=True, append_images=rest, loop=0,
               duration=[2000, 2500, 1600, 2500, 2100], disposal=2, optimize=True)
