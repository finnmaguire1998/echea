// The version that has been published on GitHub, such as '0.1.0'. While it is
// empty the site offers no download. Change it only after the release is
// published, so that the site never offers a file that is not there.
const published = '';

// The browser tests build the site a second time with a made-up version.
export const version = process.env.ECHEA_RELEASE || published;
export const download = version && `https://github.com/finnmaguire1998/echea/releases/download/v${version}/Echea-${version}.dmg`;
