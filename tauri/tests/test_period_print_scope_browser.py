"""Check the scope printed by both period-dynamics buttons in Chromium."""

import csv
import unittest
from pathlib import Path

import test_period_dynamics_browser as browser
from playwright.sync_api import expect
from reference_print_periods import _verify_csv
from shared_period_controls import common_period


class PeriodPrintScope(unittest.TestCase):
    setUpClass = classmethod(browser.PeriodDynamics.setUpClass.__func__)
    setUp = browser.PeriodDynamics.setUp
    serve = browser.PeriodDynamics.serve

    def open_dynamics(self):
        self.page.evaluate("""() => {
            fixture.printScenario = true;
            fixture.names[0].name = 'Контрольная работа';
            fixture.names[1].name = 'Группа Контроль';
            window.print = () => {
                const report = document.querySelector('#printReport');
                window.printScope = {
                    caption: report.querySelector('p').textContent,
                    rows: [...report.querySelectorAll('tr')].map(row => [...row.cells].map(cell => cell.textContent))
                };
            };
        }""")
        self.page.evaluate("referenceFilters.setOrganizations(['Север','Юг','Запад'])")
        common_period(self.page, "День", "2024-01-03", "2024-01-04", base="2024-01-01")
        self.view.click()
        self.panel.get_by_role("group", name="Показатель динамики").get_by_role(
            "button", name="Сумма / количество", exact=True
        ).click()

    def line_mode(self, label):
        self.panel.get_by_role("group", name="Линии", exact=True).get_by_role(
            "button", name=label, exact=True
        ).click()

    def print_both(self, composition, exported=None):
        totals = self.dynamic.locator(".period-dynamics-totals table")
        points_toggle = self.dynamic.get_by_role(
            "button", name="Таблица точек", exact=True
        )
        if points_toggle.get_attribute("aria-pressed") != "true":
            points_toggle.click()
        points = self.dynamic.get_by_role("table").filter(
            has=self.page.get_by_role("columnheader", name="Значение базы", exact=True)
        )
        for point_page, table, button in [
            (False, totals, "Печать итогов"),
            (True, points, "Печать страницы"),
        ]:
            self.page.evaluate("window.printScope = null")
            self.dynamic.get_by_role("button", name=button, exact=True).click()
            printed = self.page.evaluate("window.printScope")
            self.assertIsNotNone(printed)
            self.assertIn("Подразделения: Север, Юг, Запад", printed["caption"])
            suffix = " · текущая страница" if point_page else ""
            self.assertTrue(
                printed["caption"].endswith(" · Состав: " + composition + suffix),
                printed,
            )
            self.assertNotIn("Восток", printed["caption"])
            self.assertIn("Сумма / количество", printed["caption"])
            self.assertIn("Шаг: день", printed["caption"])
            self.assertEqual("текущая страница" in printed["caption"], point_page)
            for stamp in ("01.01.2024", "02.01.2024", "03.01.2024", "04.01.2024"):
                self.assertIn(stamp, printed["caption"])
            visible = table.locator("tr").evaluate_all(
                "(rows) => rows.map(row => [...row.cells].map(cell => cell.textContent))"
            )
            self.assertEqual(printed["rows"], visible)
            if exported is not None:
                _verify_csv(visible, exported, points=point_page)

    def test_print_scope_distinguishes_work_and_group_in_both_line_modes(self):
        self.open_dynamics()
        composition = self.panel.get_by_label("Состав показателя")
        for index, name, label in [
            (0, "Контрольная работа", "Контрольная работа"),
            (1, "Группа Контроль", "Группа Контроль (группа)"),
        ]:
            self.page.evaluate(
                """async index => {
                const entry = fixture.names[index];
                await referenceFilters.setWorks(false, [[entry.key, entry]]);
            }""",
                index,
            )
            for mode in ("Работы и группы", "Подразделения"):
                with self.subTest(selection=name, mode=mode):
                    self.line_mode(mode)
                    if mode == "Подразделения":
                        composition.select_option("selected")
                    with self.page.expect_download() as downloading:
                        self.dynamic.get_by_role(
                            "button", name="Скачать таблицу CSV: Динамика периодов"
                        ).click()
                    with Path(downloading.value.path()).open(
                        encoding="utf-8-sig"
                    ) as stream:
                        exported = list(csv.reader(stream, delimiter=";"))
                    self.assertIn(["Подразделения", "Север, Юг, Запад"], exported)
                    self.assertIn(["Состав", name], exported)
                    self.print_both(label, exported)

    def test_print_scope_matches_effective_composition_and_bounds_the_list(self):
        self.open_dynamics()
        self.line_mode("Подразделения")
        composition = self.panel.get_by_label("Состав показателя")
        totals = self.dynamic.locator(".period-dynamics-totals table")
        composition.select_option("all")
        expect(totals).to_contain_text("Север")
        self.print_both("Все работы")
        self.page.evaluate(
            "referenceFilters.setWorks(true, [], false, false, ['group:g'])"
        )
        composition.select_option("selected")
        expect(totals).to_contain_text("Юг")
        self.print_both("Все работы, кроме выбранных групп (1)")
        self.page.evaluate("""() => {
            fixture.names.push({key: 'work:d', name: 'Дельта', kind: 'work'});
            return referenceFilters.setWorks(false, fixture.names.map(entry => [entry.key, entry]));
        }""")
        expect(totals).to_contain_text("Запад")
        self.print_both(
            "Контрольная работа, Группа Контроль (группа), Бета, Гамма и ещё 1"
        )


if __name__ == "__main__":
    unittest.main()
