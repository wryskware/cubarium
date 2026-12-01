//! Face-certificate oracle. Two neighbours along Z: project four corners for
//! the certificate, then independently cast a ray through every raster sample.
#[derive(Clone, Copy)]
struct BoxFace {
    x: f64,
    z: f64,
    half: f64,
    hole: bool,
    drape: bool,
    listed: bool,
}

impl BoxFace {
    fn bounds(self, eye: f64) -> [f64; 4] {
        let scale = 144.0 / self.z;
        [(self.x - self.half - eye) * scale, (self.x + self.half - eye) * scale,
         -self.half * scale, self.half * scale]
    }

    fn ray(self, eye: f64, pixel: [f64; 2]) -> bool {
        let x = eye + pixel[0] * self.z / 144.0 - self.x;
        let y = pixel[1] * self.z / 144.0;
        self.listed && x >= -self.half && x < self.half && y >= -self.half && y < self.half
            && !(self.hole && x.abs() < 0.2 && y.abs() < 0.2)
            && (!self.drape || x.abs() < 0.1)
    }
}

fn certificate(subject: BoxFace, wall: BoxFace, eye: f64) -> bool {
    let a = subject.bounds(eye);
    let b = wall.bounds(eye);
    wall.listed && !wall.drape && !wall.hole && wall.half == 0.5 && wall.z > 0.0 && wall.z < subject.z
        && b[0] > -128.0 && b[1] < 128.0 && b[2] > -128.0 && b[3] < 128.0
        && (a == b || a[0] > b[0] + 1.0 && a[1] < b[1] - 1.0 && a[2] > b[2] + 1.0 && a[3] < b[3] - 1.0)
}

#[test]
fn covered_plant_face_agrees_with_sample_rays_for_shear_growth_fade_and_holes() {
    let cell = BoxFace { x: 0.0, z: 3.0, half: 0.5, hole: false, drape: false, listed: true };
    let wall = BoxFace { z: 2.0, ..cell };
    let mut accepted = 0;
    let mut visible = 0;
    for subject_half in [0.15, 0.5] {
        let subject = BoxFace { half: subject_half, ..cell };
        for x in [-0.65, -0.1, 0.0, 0.2, 0.6] {
            for variant in [wall, BoxFace { half: 0.3, ..wall }, BoxFace { half: 0.1, ..wall },
                BoxFace { hole: true, ..wall }, BoxFace { drape: true, ..wall },
                BoxFace { listed: false, ..wall }] {
                let neighbour = BoxFace { x, ..variant };
                for eye in [-0.4, 0.0, 0.5] {
                    let drop_face = certificate(subject, neighbour, eye);
                    let exposed = (-90..90).any(|y| (-90..90).any(|x| {
                        let pixel = [f64::from(x) + 0.5, f64::from(y) + 0.5];
                        subject.ray(eye, pixel) && !neighbour.ray(eye, pixel)
                    }));
                    assert!(!exposed || !drop_face, "eye={eye}, shear={x}, radius={subject_half}");
                    accepted += usize::from(drop_face);
                    visible += usize::from(exposed);
                }
            }
        }
    }
    assert!(accepted > 0 && visible > 0);
}
