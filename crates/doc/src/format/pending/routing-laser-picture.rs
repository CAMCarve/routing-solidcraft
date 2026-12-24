//! A routing toolpath's `"kind"` may be a new one, `"laser_picture"`: a canvas's picture burned by a
//! laser, with the picture's place, the lines' spacing and angle, `"shading"` (`"grayscale"`,
//! `"dots"` or `"pattern"`), the powers, the feed and the overscan. No older design has one, and every
//! older design loads and saves as before. The last release refuses a design that has one, as it
//! refuses any kind of toolpath it does not know.
