import { expect, test } from "vite-plus/test";
import { seconds } from "../web/format.ts";

test("a run takes seconds with one decimal, short or long", () => {
  expect([seconds(2479), seconds(24_200), seconds(40)]).toEqual(["2.5 s", "24.2 s", "0.0 s"]);
});
