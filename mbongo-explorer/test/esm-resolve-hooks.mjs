// Test-only module hooks for the compiled lib/ in .test-build/.
//
// tsc emits the ESM import specifiers as written in lib/ ("./rpc"), and Node's
// ESM resolver requires the file extension. This adds ".js" to an extensionless
// relative import made from inside .test-build/, and changes nothing else.
export async function resolve(specifier, context, next) {
  const relative = specifier.startsWith("./") || specifier.startsWith("../");
  const fromBuild = context.parentURL?.includes("/.test-build/") ?? false;
  if (relative && fromBuild && !/\.[cm]?js$/.test(specifier)) {
    return next(`${specifier}.js`, context);
  }
  return next(specifier, context);
}
