"""Regression checks for accented capitals slipping below their neighbours."""

from pathlib import Path
import sys
import unittest

import numpy as np
from PIL import Image

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from film_typography import font, text


class FrenchTypographyTests(unittest.TestCase):
    def render(self, value, display, spacing=0, italic=False):
        image = Image.new("RGB", (900, 260))
        text(image, (20, 90), value, 96, (255, 255, 255), display, spacing, italic)
        return np.array(image)

    def test_accents_leave_capital_bodies_on_the_baseline(self):
        for display in (False, True):
            baseline = 90 - font(96, display).getbbox("H", anchor="ls")[1]
            for plain, accented in [("E", "É"), ("E", "È"), ("E", "Ê"),
                                    ("A", "À")]:
                with self.subTest(display=display, accented=accented):
                    reference = self.render(plain, display)
                    actual = self.render(accented, display)
                    # Ignore accents above cap height; the letter body must not move.
                    np.testing.assert_array_equal(actual[90:baseline], reference[90:baseline])

    def test_cedilla_extends_down_without_moving_the_cap_top(self):
        for display in (False, True):
            # Some fonts redraw C's outline for Ç, so compare alignment, not identical pixels.
            plain = np.flatnonzero(self.render("C", display).any(axis=(1, 2)))
            accented = np.flatnonzero(self.render("Ç", display).any(axis=(1, 2)))
            self.assertLessEqual(abs(int(plain[0]) - int(accented[0])), 1)
            self.assertGreater(accented[-1], plain[-1])

    def test_tracking_does_not_move_accented_letters_down(self):
        for display in (False, True):
            baseline = 90 - font(96, display).getbbox("H", anchor="ls")[1]
            reference = self.render("LUMIERE", display, 5)
            actual = self.render("LUMIÈRE", display, 5)
            np.testing.assert_array_equal(actual[90:baseline], reference[90:baseline])

    def test_decomposed_accents_match_precomposed_text(self):
        for display in (False, True):
            np.testing.assert_array_equal(
                self.render("É È Ê À Ç", display, 5),
                self.render("E\u0301 E\u0300 E\u0302 A\u0300 C\u0327", display, 5),
            )

    def test_italic_accents_preserve_the_capital_baseline(self):
        baseline = 90 - font(96, True, True).getbbox("H", anchor="ls")[1]
        for plain, accented in [("E", "É"), ("E", "È"), ("A", "À")]:
            reference = self.render(plain, True, italic=True)
            actual = self.render(accented, True, italic=True)
            # Helvetica's accented italic outlines differ slightly from the base
            # glyph. Their occupied body rows must still start and end together.
            expected_rows = np.flatnonzero(reference[90:].any(axis=(1, 2)))
            actual_rows = np.flatnonzero(actual[90:].any(axis=(1, 2)))
            np.testing.assert_array_equal(actual_rows[[0, -1]], expected_rows[[0, -1]])
            self.assertLessEqual(90 + actual_rows[-1], baseline)


if __name__ == "__main__":
    unittest.main()
