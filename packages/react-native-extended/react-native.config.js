module.exports = {
  dependency: {
    platforms: {
      android: {
        libraryName: "RnxExtendedSpec",
        cxxModuleCMakeListsPath: "src/main/jni/CMakeLists.txt",
        cxxModuleCMakeListsModuleName: "rnx_extended_cxxmodule",
        cxxModuleHeaderName: "RnxExtendedTurboModule",
      },
      ios: {
        podspecPath: "./react-native-extended.podspec",
      },
    },
  },
};
