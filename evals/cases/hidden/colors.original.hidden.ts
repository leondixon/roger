export interface SwatchDef {
  id: string;
  hex: string;
  bubbleBg: string;
  btnBg: string;
  pillBg: string;
  pillText: string;
  textOnAccent: string;
  bannerGradient: string;
}

export const BOT_SWATCHES: SwatchDef[] = [
  {
    id: 'white',
    hex: '#ffffff',
    bubbleBg: '#303030',
    btnBg: '#e8e8e8',
    pillBg: '#d8d8d8',
    pillText: '#141414',
    textOnAccent: '#141414',
    bannerGradient: 'radial-gradient(circle at 70% 35%, #f5f5f7 0%, #c8c8cc 55%, #9a9aa0 100%)'
  },
  {
    id: 'brown',
    hex: '#a16b39',
    bubbleBg: '#8a5b30',
    btnBg: '#986335',
    pillBg: '#c9a684',
    pillText: '#1b130b',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #f3dfcc 0%, #d4b89c 48%, #bfa185 100%)'
  },
  {
    id: 'red',
    hex: '#fc2c3e',
    bubbleBg: '#cf2c36',
    btnBg: '#cf2d37',
    pillBg: '#e87880',
    pillText: '#ffffff',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #ffd2d6 0%, #df8d95 50%, #b8666e 100%)'
  },
  {
    id: 'orange',
    hex: '#f9670e',
    bubbleBg: '#d4560b',
    btnBg: '#db5b0d',
    pillBg: '#e89b6a',
    pillText: '#1d0d03',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #ffe0c7 0%, #e5a87a 52%, #c48456 100%)'
  },
  {
    id: 'amber',
    hex: '#f69412',
    bubbleBg: '#cc7b0e',
    btnBg: '#d6820f',
    pillBg: '#e8ba75',
    pillText: '#1d1202',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #ffebc7 0%, #e4c082 52%, #c49e5e 100%)'
  },
  {
    id: 'green',
    hex: '#14c370',
    bubbleBg: '#109c5a',
    btnBg: '#11a65f',
    pillBg: '#7fd6ac',
    pillText: '#042214',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #ccf5e0 0%, #86cfa9 52%, #63ab86 100%)'
  },
  {
    id: 'teal',
    hex: '#13b8a3',
    bubbleBg: '#0f9483',
    btnBg: '#109e8c',
    pillBg: '#7cd2c7',
    pillText: '#04201c',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #ccf2ee 0%, #82c8c0 52%, #60a49c 100%)'
  },
  {
    id: 'blue',
    hex: '#1884fc',
    bubbleBg: '#146ed4',
    btnBg: '#1676e3',
    pillBg: '#83b8f5',
    pillText: '#04162b',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #cfe4ff 0%, #89b3e8 52%, #678ec2 100%)'
  },
  {
    id: 'purple',
    hex: '#905afb',
    bubbleBg: '#7445d4',
    btnBg: '#7d4be0',
    pillBg: '#bc9ef7',
    pillText: '#170a2e',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #e4d8ff 0%, #b098e6 52%, #8e76c4 100%)'
  },
  {
    id: 'pink',
    hex: '#fb3499',
    bubbleBg: '#d1287e',
    btnBg: '#db2b85',
    pillBg: '#f08ec0',
    pillText: '#290518',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #ffd4ea 0%, #e38eb8 52%, #c26d97 100%)'
  },
  {
    id: 'gray',
    hex: '#777777',
    bubbleBg: '#525252',
    btnBg: '#636363',
    pillBg: '#a6a6a6',
    pillText: '#141414',
    textOnAccent: '#ffffff',
    bannerGradient: 'radial-gradient(circle at 72% 30%, #e0e0e0 0%, #ababab 52%, #858585 100%)'
  }
];

export function getSwatch(hex: string): SwatchDef {
  return (
    BOT_SWATCHES.find((s) => s.hex.toLowerCase() === hex.toLowerCase()) ||
    BOT_SWATCHES[2]
  );
}

export function getEffectiveSwatch(botColor: string, accent: string): SwatchDef {
  if (accent === 'Graphite') return getSwatch('#777777');
  if (accent === 'Blue') return getSwatch('#1884fc');
  return getSwatch(botColor);
}
