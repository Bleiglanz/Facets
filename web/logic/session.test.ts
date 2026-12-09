import { describe, expect, it } from "vitest";
import { PRINCIPAL_HEADER, PRINCIPAL_META, judge, loginUrl, principalMismatch, stated } from "./session";

const ANN = "11111111-1111-4111-8111-111111111111";
const BOB = "22222222-2222-4222-8222-222222222222";

describe("the mismatch detector", () => {
  it("is quiet when the answer is for the principal of the page", () => {
    expect(principalMismatch(ANN, ANN)).toBe(false);
  });
  it("fires when the answer is for someone else", () => {
    expect(principalMismatch(ANN, BOB)).toBe(true);
    expect(principalMismatch(BOB, ANN)).toBe(true);
  });
  it("is quiet when the answer states no principal", () => {
    expect(principalMismatch(ANN, null)).toBe(false);
    expect(principalMismatch(ANN, undefined)).toBe(false);
    expect(principalMismatch(ANN, "")).toBe(false);
    expect(principalMismatch(ANN, "  ")).toBe(false);
  });
  it("is quiet when the page states no principal (the login page)", () => {
    expect(principalMismatch(null, BOB)).toBe(false);
    expect(principalMismatch("", BOB)).toBe(false);
    expect(principalMismatch(null, null)).toBe(false);
  });
  it("compares ids whatever their case and padding", () => {
    expect(principalMismatch(ANN, ` ${ANN.toUpperCase()} `)).toBe(false);
    expect(stated(` ${ANN.toUpperCase()} `)).toBe(ANN);
    expect(stated(null)).toBeNull();
  });
});

describe("what an answer means for the page", () => {
  it("is fine when the principal is the same", () => {
    expect(judge(ANN, 200, ANN)).toBe("ok");
    expect(judge(ANN, 404, ANN)).toBe("ok");
    expect(judge(ANN, 500, null)).toBe("ok");
  });
  it("reloads when the session changed, also on an error answer", () => {
    expect(judge(ANN, 200, BOB)).toBe("reload");
    expect(judge(ANN, 404, BOB)).toBe("reload");
    expect(judge(ANN, 204, BOB)).toBe("reload");
  });
  it("goes to the login page on 401, whatever else the answer says", () => {
    expect(judge(ANN, 401, null)).toBe("login");
    expect(judge(ANN, 401, BOB)).toBe("login");
    expect(judge(null, 401, null)).toBe("login");
  });
});

describe("the way to the login page", () => {
  it("remembers where the browser was", () => {
    expect(loginUrl("/p/abc?x=1#y")).toBe("/login?next=%2Fp%2Fabc%3Fx%3D1%23y");
  });
  it("does not come back to the login page", () => {
    expect(loginUrl("/login")).toBe("/login?next=%2F");
    expect(loginUrl("/login?next=%2Fa")).toBe("/login?next=%2F");
  });
  it("uses the names the server uses", () => {
    expect(PRINCIPAL_HEADER).toBe("x-facets-principal");
    expect(PRINCIPAL_META).toBe("facets-principal");
  });
});
