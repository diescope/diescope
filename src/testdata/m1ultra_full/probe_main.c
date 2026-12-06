int diescope_probe_load(const unsigned char *, double, unsigned);
static unsigned char stop;
int main(void){return diescope_probe_load(&stop, 12.0, 1u<<20);}
